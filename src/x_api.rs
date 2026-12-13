use crate::feed::AccountFeed;
use crate::feed::Post;
use reqwest::Client;
use std::sync::atomic::{AtomicBool, Ordering};

/// Set after a token rejects organic_metrics, so a later hour does not repeat that request.
static ORGANIC_REJECTED: AtomicBool = AtomicBool::new(false);

/// Owned click counts. Off unless `X_ORGANIC_METRICS` is `1`, `true`, `yes`, or `on`.
pub fn organic_metrics_enabled() -> bool {
    env_flag_on(&std::env::var("X_ORGANIC_METRICS").unwrap_or_default())
}

fn env_flag_on(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

pub async fn fetch_account(
    client: &Client,
    username: &str,
    token: &str,
    organic: bool,
) -> Result<AccountFeed, String> {
    let user = get_json(client, token, &user_url(username)).await?;
    let data = user
        .get("data")
        .ok_or_else(|| api_error(&user))?;
    let id = data
        .get("id")
        .and_then(|value| value.as_str())
        .ok_or_else(|| "X user response has no id".to_string())?;
    let metrics = data.get("public_metrics");
    let mut posts = tweets(client, token, id, true, organic).await?;
    if posts.is_empty() {
        posts = tweets(client, token, id, false, organic).await?;
    }

    Ok(AccountFeed {
        name: data
            .get("name")
            .and_then(|value| value.as_str())
            .unwrap_or(username)
            .to_string(),
        username: data
            .get("username")
            .and_then(|value| value.as_str())
            .unwrap_or(username)
            .to_string(),
        followers: metric(metrics, "followers_count"),
        following: metric(metrics, "following_count"),
        posts: metric(metrics, "tweet_count"),
        lists: metric_opt(metrics, "listed_count"),
        created_at: text_field(data, "created_at"),
        pinned_tweet_id: text_field(data, "pinned_tweet_id"),
        verified_type: text_field(data, "verified_type"),
        tweets: posts,
    })
}

fn user_url(username: &str) -> String {
    format!(
        "https://api.x.com/2/users/by/username/{username}?user.fields=public_metrics,name,username,created_at,pinned_tweet_id,verified_type"
    )
}

async fn tweets(
    client: &Client,
    token: &str,
    user_id: &str,
    originals_only: bool,
    organic: bool,
) -> Result<Vec<Post>, String> {
    let organic = organic && !ORGANIC_REJECTED.load(Ordering::Relaxed);
    let response = request(client, token, &tweet_url(user_id, originals_only, organic)).await?;
    if organic && !response.status.is_success() && rejects_organic(&response.body) {
        disable_organic();
        return tweets_without_organic(client, token, user_id, originals_only).await;
    }
    let payload = decode(response)?;
    if organic && rejects_organic_value(&payload) {
        disable_organic();
        if payload.get("data").is_none() {
            return tweets_without_organic(client, token, user_id, originals_only).await;
        }
    }
    parse_posts(&payload)
}

async fn tweets_without_organic(
    client: &Client,
    token: &str,
    user_id: &str,
    originals_only: bool,
) -> Result<Vec<Post>, String> {
    let response = request(client, token, &tweet_url(user_id, originals_only, false)).await?;
    parse_posts(&decode(response)?)
}

fn tweet_url(user_id: &str, originals_only: bool, organic: bool) -> String {
    let exclude = if originals_only {
        "&exclude=retweets,replies"
    } else {
        ""
    };
    let organic_field = if organic { ",organic_metrics" } else { "" };
    format!(
        "https://api.x.com/2/users/{user_id}/tweets?max_results=10{exclude}&tweet.fields=created_at,public_metrics,conversation_id,referenced_tweets,entities,attachments{organic_field}&expansions=attachments.media&media.fields=media_key,type,public_metrics"
    )
}

fn parse_posts(payload: &serde_json::Value) -> Result<Vec<Post>, String> {
    if payload.get("data").is_none() {
        if payload.get("errors").is_some() {
            return Err(api_error(payload));
        }
        return Ok(Vec::new());
    }
    let Some(rows) = payload.get("data").and_then(|value| value.as_array()) else {
        return Ok(Vec::new());
    };
    Ok(rows
        .iter()
        .filter_map(|row| post_from_row(row, payload))
        .collect())
}

fn post_from_row(row: &serde_json::Value, payload: &serde_json::Value) -> Option<Post> {
    let id = row.get("id")?.as_str()?.to_string();
    let text = row.get("text")?.as_str()?.to_string();
    let metrics = row.get("public_metrics");
    let (media_type, video_views) = media_summary(row, payload);
    Some(Post {
        text,
        created_at: row
            .get("created_at")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string(),
        likes: metric(metrics, "like_count"),
        reposts: metric(metrics, "retweet_count"),
        replies: metric(metrics, "reply_count"),
        quotes: metric_opt(metrics, "quote_count"),
        bookmarks: metric_opt(metrics, "bookmark_count"),
        views: metric_opt(metrics, "impression_count"),
        id,
        conversation_id: text_field(row, "conversation_id"),
        kind: Some(post_kind(row)),
        media_type,
        video_views,
        expanded_urls: expanded_urls(row),
        url_link_clicks: organic_count(row, "url_link_clicks"),
        profile_clicks: organic_count(row, "user_profile_clicks"),
    })
}

fn post_kind(row: &serde_json::Value) -> String {
    let Some(refs) = row.get("referenced_tweets").and_then(|value| value.as_array()) else {
        return "original".to_string();
    };
    let types: Vec<&str> = refs
        .iter()
        .filter_map(|item| item.get("type").and_then(|value| value.as_str()))
        .collect();
    if types.iter().any(|kind| *kind == "retweeted") {
        "repost".to_string()
    } else if types.iter().any(|kind| *kind == "replied_to") {
        "reply".to_string()
    } else if types.iter().any(|kind| *kind == "quoted") {
        "quote".to_string()
    } else {
        "original".to_string()
    }
}

fn expanded_urls(row: &serde_json::Value) -> Option<String> {
    let urls = row.pointer("/entities/urls")?.as_array()?;
    let mut out = Vec::new();
    for url in urls {
        let Some(value) = url
            .get("unwound_url")
            .or_else(|| url.get("expanded_url"))
            .and_then(|item| item.as_str())
        else {
            continue;
        };
        if value.is_empty() || out.iter().any(|seen| seen == value) {
            continue;
        }
        out.push(value.to_string());
    }
    if out.is_empty() {
        None
    } else {
        Some(out.join("\n"))
    }
}

fn media_summary(row: &serde_json::Value, payload: &serde_json::Value) -> (Option<String>, Option<u64>) {
    let Some(keys) = row.pointer("/attachments/media_keys").and_then(|value| value.as_array()) else {
        return (None, None);
    };
    let catalog = payload.pointer("/includes/media").and_then(|value| value.as_array());
    let mut types = Vec::new();
    let mut views: Option<u64> = None;
    for key in keys {
        let Some(key) = key.as_str() else { continue };
        let Some(item) = catalog.and_then(|rows| {
            rows.iter()
                .find(|item| item.get("media_key").and_then(|value| value.as_str()) == Some(key))
        }) else {
            continue;
        };
        let Some(kind) = item.get("type").and_then(|value| value.as_str()) else {
            continue;
        };
        if !types.iter().any(|seen| seen == kind) {
            types.push(kind.to_string());
        }
        if kind == "video" || kind == "animated_gif" {
            if let Some(count) = item.pointer("/public_metrics/view_count").and_then(|value| value.as_u64()) {
                views = Some(views.unwrap_or(0) + count);
            }
        }
    }
    let media_type = if types.is_empty() {
        None
    } else {
        Some(types.join(","))
    };
    (media_type, views)
}

fn organic_count(row: &serde_json::Value, name: &str) -> Option<u64> {
    row.get("organic_metrics")?.get(name)?.as_u64()
}

fn disable_organic() {
    if !ORGANIC_REJECTED.swap(true, Ordering::Relaxed) {
        crate::log_line(
            "X token does not allow organic_metrics; link and profile clicks will stay empty.",
        );
    }
}

fn rejects_organic(body: &str) -> bool {
    body.contains("organic_metrics")
}

fn rejects_organic_value(payload: &serde_json::Value) -> bool {
    payload
        .get("errors")
        .and_then(|value| value.as_array())
        .is_some_and(|errors| {
            errors.iter().any(|error| {
                error
                    .to_string()
                    .contains("organic_metrics")
            })
        })
}

fn text_field(value: &serde_json::Value, name: &str) -> Option<String> {
    value
        .get(name)
        .and_then(|item| item.as_str())
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn metric(metrics: Option<&serde_json::Value>, name: &str) -> u64 {
    metric_opt(metrics, name).unwrap_or(0)
}

fn metric_opt(metrics: Option<&serde_json::Value>, name: &str) -> Option<u64> {
    metrics?.get(name)?.as_u64()
}

struct HttpBody {
    status: reqwest::StatusCode,
    body: String,
}

async fn request(client: &Client, token: &str, url: &str) -> Result<HttpBody, String> {
    let response = client
        .get(url)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|error| format!("X request failed: {error}"))?;
    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|error| format!("X response unreadable: {error}"))?;
    Ok(HttpBody { status, body })
}

fn decode(response: HttpBody) -> Result<serde_json::Value, String> {
    if !response.status.is_success() {
        return Err(format!("X API {}: {}", response.status, clip(&response.body)));
    }
    serde_json::from_str(&response.body).map_err(|error| format!("X JSON: {error}"))
}

async fn get_json(client: &Client, token: &str, url: &str) -> Result<serde_json::Value, String> {
    decode(request(client, token, url).await?)
}

fn api_error(value: &serde_json::Value) -> String {
    value
        .pointer("/errors/0/detail")
        .or_else(|| value.pointer("/errors/0/message"))
        .or_else(|| value.pointer("/errors/0/title"))
        .and_then(|item| item.as_str())
        .map(|message| format!("X API: {}", clip(message)))
        .unwrap_or_else(|| "X API returned no user".to_string())
}

fn clip(text: &str) -> String {
    text.chars().take(180).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tweet_query_stays_on_one_call_and_adds_context_fields() {
        let url = tweet_url("99", true, true);
        assert!(url.contains("exclude=retweets,replies"));
        assert!(url.contains("conversation_id"));
        assert!(url.contains("referenced_tweets"));
        assert!(url.contains("entities"));
        assert!(url.contains("attachments"));
        assert!(url.contains("organic_metrics"));
        assert!(url.contains("expansions=attachments.media"));
        assert!(url.contains("media.fields=media_key,type,public_metrics"));
        assert!(!url.contains("non_public"));
        assert!(!tweet_url("99", true, false).contains("organic_metrics"));
        assert!(!tweet_url("99", false, true).contains("exclude="));
        let user = user_url("sammyisredhead");
        assert!(user.contains("created_at"));
        assert!(user.contains("pinned_tweet_id"));
        assert!(user.contains("verified_type"));
        assert!(!user.contains("/tweets"));
        assert!(!env_flag_on(""));
        assert!(!env_flag_on("false"));
        assert!(env_flag_on("1"));
        assert!(env_flag_on(" YES "));
    }

    #[test]
    fn post_keeps_id_kind_media_urls_and_clicks() {
        let payload = serde_json::json!({
            "data": [{
                "id": "111",
                "text": "See https://t.co/abc",
                "created_at": "2026-12-08T15:00:00.000Z",
                "conversation_id": "111",
                "public_metrics": {
                    "like_count": 3,
                    "retweet_count": 1,
                    "reply_count": 0,
                    "quote_count": 0,
                    "bookmark_count": 1,
                    "impression_count": 20
                },
                "organic_metrics": {"url_link_clicks": 4, "user_profile_clicks": 2},
                "referenced_tweets": [{"type": "quoted", "id": "999"}],
                "entities": {"urls": [{
                    "url": "https://t.co/abc",
                    "expanded_url": "https://example.com/a",
                    "unwound_url": "https://example.com/final"
                }]},
                "attachments": {"media_keys": ["3_1", "7_2"]}
            }],
            "includes": {"media": [
                {"media_key": "3_1", "type": "photo"},
                {"media_key": "7_2", "type": "video", "public_metrics": {"view_count": 80}}
            ]}
        });
        let posts = parse_posts(&payload).unwrap();
        assert_eq!(posts.len(), 1);
        let post = &posts[0];
        assert_eq!(post.id, "111");
        assert_eq!(post.kind.as_deref(), Some("quote"));
        assert_eq!(post.conversation_id.as_deref(), Some("111"));
        assert_eq!(post.media_type.as_deref(), Some("photo,video"));
        assert_eq!(post.video_views, Some(80));
        assert_eq!(post.expanded_urls.as_deref(), Some("https://example.com/final"));
        assert_eq!(post.url_link_clicks, Some(4));
        assert_eq!(post.profile_clicks, Some(2));
        assert_eq!(post.views, Some(20));
    }

    #[test]
    fn missing_clicks_and_media_stay_empty() {
        let payload = serde_json::json!({
            "data": [{
                "id": "5",
                "text": "Just words",
                "created_at": "2026-12-08T15:00:00.000Z",
                "public_metrics": {"like_count": 1, "retweet_count": 0, "reply_count": 0, "impression_count": 9}
            }]
        });
        let post = &parse_posts(&payload).unwrap()[0];
        assert_eq!(post.kind.as_deref(), Some("original"));
        assert_eq!(post.media_type, None);
        assert_eq!(post.video_views, None);
        assert_eq!(post.expanded_urls, None);
        assert_eq!(post.url_link_clicks, None);
        assert_eq!(post.profile_clicks, None);
    }

    #[test]
    fn organic_field_error_is_recognized_without_dropping_posts() {
        let payload = serde_json::json!({
            "data": [{
                "id": "5",
                "text": "Still here",
                "created_at": "2026-12-08T15:00:00.000Z",
                "public_metrics": {"like_count": 1, "retweet_count": 0, "reply_count": 0}
            }],
            "errors": [{"message": "The organic_metrics field is not available"}]
        });
        assert!(rejects_organic_value(&payload));
        assert_eq!(parse_posts(&payload).unwrap()[0].id, "5");
        assert!(rejects_organic("X API 400: organic_metrics is not allowed"));
        assert!(!rejects_organic("X API 403: Forbidden"));
    }
}
