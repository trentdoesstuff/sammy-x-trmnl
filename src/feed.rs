use crate::layout::{render_png, ScreenContent};
use crate::x_api;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::header;
use axum::response::IntoResponse;
use axum::response::Response;
use chrono::{DateTime, Datelike, NaiveDate, Timelike, Utc, Weekday};
use chrono_tz::{America::New_York, Tz};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::Mutex;

#[derive(Clone, Serialize, Deserialize)]
pub struct Post {
    pub text: String,
    pub created_at: String,
    pub likes: u64,
    pub reposts: u64,
    pub replies: u64,
    #[serde(default)]
    pub quotes: Option<u64>,
    #[serde(default)]
    pub bookmarks: Option<u64>,
    #[serde(default)]
    pub views: Option<u64>,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub conversation_id: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub media_type: Option<String>,
    #[serde(default)]
    pub video_views: Option<u64>,
    #[serde(default)]
    pub expanded_urls: Option<String>,
    #[serde(default)]
    pub url_link_clicks: Option<u64>,
    #[serde(default)]
    pub profile_clicks: Option<u64>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct AccountFeed {
    pub name: String,
    pub username: String,
    pub followers: u64,
    pub following: u64,
    pub posts: u64,
    #[serde(default)]
    pub lists: Option<u64>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub pinned_tweet_id: Option<String>,
    #[serde(default)]
    pub verified_type: Option<String>,
    pub tweets: Vec<Post>,
}

#[derive(Clone, Serialize, Deserialize)]
struct FollowerSample {
    unix: i64,
    followers: u64,
}

struct Cache {
    account: Option<AccountFeed>,
    fetched_at: Option<DateTime<Tz>>,
    history: Vec<FollowerSample>,
    daily: Vec<DailyCount>,
    discord_posted: Option<i64>,
    index: usize,
    images: Vec<(String, Bytes)>,
    note: Option<String>,
}

pub struct FeedInner {
    client: Client,
    fixed: Option<AccountFeed>,
    cache: Mutex<Cache>,
}

pub type SharedFeed = Arc<FeedInner>;

const ACTIVE_START_HOUR: u32 = 7;

impl FeedInner {
    pub fn live() -> SharedFeed {
        let saved = load_saved();
        let daily = saved
            .as_ref()
            .map(|saved| saved.daily.clone())
            .unwrap_or_default();
        Arc::new(Self {
            client: Client::builder()
                .timeout(std::time::Duration::from_secs(8))
                .build()
                .expect("http client"),
            fixed: None,
            cache: Mutex::new(Cache {
                account: saved.as_ref().map(|saved| saved.account.clone()),
                fetched_at: saved.as_ref().map(|saved| saved.fetched_at),
                history: saved.as_ref().map(|saved| saved.history.clone()).unwrap_or_default(),
                daily,
                discord_posted: saved.and_then(|saved| saved.discord_posted),
                index: 0,
                images: Vec::new(),
                note: None,
            }),
        })
    }

    /// Hourly X refresh for the long-running server. Display requests never start it.
    pub fn spawn_hourly_refresh(self: &Arc<Self>) {
        let feed = Arc::clone(self);
        tokio::spawn(async move {
            feed.refresh_loop().await;
        });
    }

    #[cfg(test)]
    pub fn fixed(account: AccountFeed) -> SharedFeed {
        Arc::new(Self {
            client: Client::builder()
                .timeout(std::time::Duration::from_secs(8))
                .build()
                .expect("http client"),
            fixed: Some(account),
            cache: Mutex::new(Cache {
                account: None,
                fetched_at: None,
                history: Vec::new(),
                daily: Vec::new(),
                discord_posted: None,
                index: 0,
                images: Vec::new(),
                note: None,
            }),
        })
    }

    pub async fn screen(&self, width: u32, height: u32) -> (String, String) {
        let mut cache = self.cache.lock().await;
        if cache.account.is_none() {
            if let Some(account) = &self.fixed {
                cache.account = Some(account.clone());
            }
        }
        let account = cache
            .account
            .clone()
            .unwrap_or_else(paused_account);
        let tweet_count = account.tweets.len();
        let index = if tweet_count == 0 {
            0
        } else {
            cache.index % tweet_count
        };
        let (text, time, likes, reposts, replies, quotes, bookmarks, views) = if tweet_count == 0 {
            (
                cache
                    .note
                    .clone()
                    .unwrap_or_else(|| "No posts".to_string()),
                String::new(),
                0,
                0,
                0,
                None,
                None,
                None,
            )
        } else {
            let post = &account.tweets[index];
            (
                post.text.clone(),
                short_time(&post.created_at),
                post.likes,
                post.reposts,
                post.replies,
                post.quotes,
                post.bookmarks,
                post.views,
            )
        };
        let now = now_et();
        let (hourly, hourly_labels) = hourly_changes(&cache.history, now);
        let hourly_labels: Vec<&str> = hourly_labels.iter().map(String::as_str).collect();
        let (daily, daily_labels) = daily_changes(&cache.history, now);
        let updated = cache.fetched_at.map(updated_label).unwrap_or_default();
        let heat = best_hour_heatmap(&cache.history, now);
        let heat_rows: Vec<crate::layout::HeatRow> = heat
            .rows
            .iter()
            .map(|row| crate::layout::HeatRow {
                label: &row.label,
                gains: &row.gains,
                today: row.today,
            })
            .collect();
        let content = ScreenContent {
            account_name: &account.name,
            username: &account.username,
            followers: account.followers,
            following: account.following,
            posts: account.posts,
            lists: account.lists,
            post_text: &text,
            post_time: &time,
            likes,
            reposts,
            replies,
            quotes,
            bookmarks,
            views,
            updated: &updated,
            hourly: &hourly,
            hourly_labels: &hourly_labels,
            daily: &daily,
            daily_labels: &daily_labels,
            heat_hours: &heat.hours,
            heat_rows: &heat_rows,
            best_hour: heat.best,
        };
        let png = render_png(&content, width, height);
        let reused = cache.images.last().and_then(|(name, bytes)| {
            (bytes.as_ref() == png.as_slice()).then(|| name.clone())
        });
        if let Some(name) = reused {
            if tweet_count > 0 {
                cache.index = cache.index.wrapping_add(1);
            }
            return (name.clone(), format!("/images/{name}.png"));
        }
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        let filename = format!("x{index:02}-{stamp:010}");
        let path = format!("/images/{filename}.png");
        cache.images.push((filename.clone(), Bytes::from(png)));
        if cache.images.len() > 6 {
            cache.images.remove(0);
        }
        if tweet_count > 0 {
            cache.index = cache.index.wrapping_add(1);
        }
        (filename, path)
    }

    /// How long the device should sleep. A current snapshot waits until just after
    /// the next hour's fetch. A missing snapshot for this hour is retried in a minute
    /// so a wake that races the fetch does not keep the previous hour on screen.
    pub async fn refresh_rate(&self) -> u64 {
        let cache = self.cache.lock().await;
        refresh_after(now_et(), cache.fetched_at)
    }

    pub async fn png(&self, filename: &str) -> Option<Bytes> {
        let cache = self.cache.lock().await;
        cache
            .images
            .iter()
            .find(|(name, _)| name == filename)
            .map(|(_, bytes)| bytes.clone())
    }

    async fn refresh_loop(&self) {
        if x_api::organic_metrics_enabled() {
            crate::log_line("Organic click metrics are on.");
        } else {
            crate::log_line("Organic click metrics are off.");
        }
        if collect_overnight_enabled() {
            crate::log_line("Overnight X collection is on.");
        } else {
            crate::log_line("Overnight X collection is off.");
        }
        loop {
            let now = now_et();
            let overnight = collect_overnight_enabled();
            self.store_finished_days(now).await;
            let due = {
                let cache = self.cache.lock().await;
                should_fetch_with(now, cache.fetched_at, overnight)
            };
            if due {
                self.fetch_from_x(now).await;
            } else if now.hour() >= ACTIVE_START_HOUR {
                self.post_discord().await;
            }
            let next = next_collect(now, overnight);
            if next.hour() == 0 && !overnight {
                crate::log_line(format!(
                    "Daily follower count at {}, no X call",
                    next.format("%Y-%m-%d %H:%M %Z")
                ));
            } else {
                crate::log_line(format!(
                    "Next X check at {}",
                    next.format("%Y-%m-%d %H:%M %Z")
                ));
            }
            tokio::time::sleep(pause_until(now, next)).await;
        }
    }

    async fn store_finished_days(&self, now: DateTime<Tz>) {
        let mut cache = self.cache.lock().await;
        let Some(account) = cache.account.clone() else {
            return;
        };
        let Some(fetched_at) = cache.fetched_at else {
            return;
        };
        let history_for_close = cache.history.clone();
        if !record_daily_closes(&mut cache.daily, &history_for_close, now.date_naive()) {
            return;
        }
        let history = cache.history.clone();
        let daily = cache.daily.clone();
        let posted = cache.discord_posted;
        drop(cache);
        save_feed(&account, fetched_at, &history, &daily, posted);
        crate::log_line("Stored the daily follower count for the finished day.");
    }

    async fn fetch_from_x(&self, now: DateTime<Tz>) {
        let (username, token) = match credentials() {
            Some(pair) => pair,
            None => {
                let mut cache = self.cache.lock().await;
                if cache.account.is_none() {
                    cache.account = Some(missing_credentials());
                }
                return;
            }
        };

        match x_api::fetch_account(
            &self.client,
            &username,
            &token,
            x_api::organic_metrics_enabled(),
        )
        .await
        {
            Ok(account) => {
                let mut cache = self.cache.lock().await;
                record_sample(&mut cache.history, now, account.followers);
                let history_for_close = cache.history.clone();
                record_daily_closes(&mut cache.daily, &history_for_close, now.date_naive());
                let history = cache.history.clone();
                let daily = cache.daily.clone();
                let posted = cache.discord_posted;
                drop(cache);
                save_feed(&account, now, &history, &daily, posted);
                crate::history::record_hourly(&account, now);
                let mut cache = self.cache.lock().await;
                cache.account = Some(account);
                cache.fetched_at = Some(now);
                cache.note = None;
                cache.index = 0;
                crate::log_line("Saved a fresh X snapshot for this hour.");
                drop(cache);
                if now.hour() >= ACTIVE_START_HOUR {
                    self.post_discord().await;
                }
            }
            Err(error) => {
                let mut cache = self.cache.lock().await;
                if cache.account.is_none() {
                    cache.account = Some(error_account(&username, &error));
                }
                if let Some(account) = cache.account.clone() {
                    let history_for_close = cache.history.clone();
                    record_daily_closes(&mut cache.daily, &history_for_close, now.date_naive());
                    save_feed(
                        &account,
                        now,
                        &cache.history,
                        &cache.daily,
                        cache.discord_posted,
                    );
                }
                cache.note = Some(error);
                cache.fetched_at = Some(now);
                crate::log_line("X check failed; keeping the saved posts until the next hour.");
            }
        }
    }

    async fn post_discord(&self) {
        let Some(url) = crate::discord::webhook_url() else {
            return;
        };
        let prepared = {
            let cache = self.cache.lock().await;
            let Some(account) = cache.account.clone() else {
                return;
            };
            if matches!(account.name.as_str(), "Paused" | "Not configured" | "X API") {
                return;
            }
            let Some(fetched_at) = cache.fetched_at else {
                return;
            };
            let already = cache.discord_posted.is_some_and(|posted| {
                sample_time(posted).is_some_and(|posted_at| {
                    posted_at.date_naive() == fetched_at.date_naive()
                        && posted_at.hour() == fetched_at.hour()
                })
            });
            if already {
                return;
            }
            let tweet_count = account.tweets.len();
            let index = if tweet_count == 0 {
                0
            } else {
                cache.index % tweet_count
            };
            let post = account.tweets.get(index);
            let (hourly, hourly_labels) = hourly_changes(&cache.history, fetched_at);
            let hourly_labels: Vec<&str> = hourly_labels.iter().map(String::as_str).collect();
            let (daily, daily_labels) = daily_changes(&cache.history, fetched_at);
            let text = post.map(|post| post.text.clone()).unwrap_or_default();
            let time = post
                .map(|post| short_time(&post.created_at))
                .unwrap_or_default();
            let likes = post.map(|post| post.likes).unwrap_or(0);
            let reposts = post.map(|post| post.reposts).unwrap_or(0);
            let replies = post.map(|post| post.replies).unwrap_or(0);
            let quotes = post.and_then(|post| post.quotes);
            let bookmarks = post.and_then(|post| post.bookmarks);
            let views = post.and_then(|post| post.views);
            let updated = updated_label(fetched_at);
            let heat = best_hour_heatmap(&cache.history, fetched_at);
            let heat_rows: Vec<crate::layout::HeatRow> = heat
                .rows
                .iter()
                .map(|row| crate::layout::HeatRow {
                    label: &row.label,
                    gains: &row.gains,
                    today: row.today,
                })
                .collect();
            let content = ScreenContent {
                account_name: &account.name,
                username: &account.username,
                followers: account.followers,
                following: account.following,
                posts: account.posts,
                lists: account.lists,
                post_text: &text,
                post_time: &time,
                likes,
                reposts,
                replies,
                quotes,
                bookmarks,
                views,
                updated: &updated,
                hourly: &hourly,
                hourly_labels: &hourly_labels,
                daily: &daily,
                daily_labels: &daily_labels,
                heat_hours: &heat.hours,
                heat_rows: &heat_rows,
                best_hour: heat.best,
            };
            let png = render_png(&content, 800, 480);
            let message = discord_message(
                &account,
                fetched_at,
                hourly.last().copied(),
                &text,
                likes,
                reposts,
                replies,
                quotes,
                bookmarks,
                views,
            );
            (message, png, fetched_at)
        };
        let (message, png, fetched_at) = prepared;
        match crate::discord::post_screen(&self.client, &url, &message, png).await {
            Ok(()) => {
                let mut cache = self.cache.lock().await;
                cache.discord_posted = Some(fetched_at.timestamp());
                if let Some(account) = cache.account.clone() {
                    save_feed(
                        &account,
                        fetched_at,
                        &cache.history,
                        &cache.daily,
                        cache.discord_posted,
                    );
                }
                crate::log_line("Posted the hourly screen to Discord.");
            }
            Err(error) => crate::log_line(error),
        }
    }
}

fn discord_message(
    account: &AccountFeed,
    fetched_at: DateTime<Tz>,
    change: Option<i64>,
    post_text: &str,
    likes: u64,
    reposts: u64,
    replies: u64,
    quotes: Option<u64>,
    bookmarks: Option<u64>,
    views: Option<u64>,
) -> String {
    let change = match change {
        Some(value) if value > 0 => format!(" (+{value})"),
        Some(value) => format!(" ({value})"),
        None => String::new(),
    };
    let post = post_text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let post: String = post.chars().take(180).collect();
    format!(
        "{}  {} followers{change} at {:02}:00 ET\n{post}\n{} likes, {} reposts, {} replies, {} quotes, {} bookmarks, {} views",
        account.username,
        account.followers,
        fetched_at.hour(),
        likes,
        reposts,
        replies,
        count_or_na(quotes),
        count_or_na(bookmarks),
        count_or_na(views),
    )
}

fn updated_label(at: DateTime<Tz>) -> String {
    format!("updated: {}", at.format("%m/%d %H:%M"))
}

fn count_or_na(value: Option<u64>) -> String {
    value.map(|value| value.to_string()).unwrap_or_else(|| "n/a".to_string())
}

fn now_et() -> DateTime<Tz> {
    Utc::now().with_timezone(&New_York)
}

/// One X refresh per clock hour from 7am until midnight, US Eastern. Midnight through 6:59am stays on the saved posts.
#[cfg(test)]
fn should_fetch(now: DateTime<Tz>, last: Option<DateTime<Tz>>) -> bool {
    should_fetch_with(now, last, false)
}

/// Same hourly rule. With `overnight`, midnight through 6:59am is collected too. The panel still sleeps.
fn should_fetch_with(now: DateTime<Tz>, last: Option<DateTime<Tz>>, overnight: bool) -> bool {
    if now.hour() < ACTIVE_START_HOUR && !overnight {
        return false;
    }
    match last {
        None => true,
        Some(last) => last.date_naive() != now.date_naive() || last.hour() != now.hour(),
    }
}

/// When the background job should wake next. Outside 7am–midnight that is 7:00am Eastern, never an API call.
fn next_check(now: DateTime<Tz>) -> DateTime<Tz> {
    let next = if now.hour() < ACTIVE_START_HOUR {
        now.date_naive()
            .and_hms_opt(ACTIVE_START_HOUR, 0, 0)
            .expect("7am")
    } else if now.hour() == 23 {
        now.date_naive()
            .succ_opt()
            .expect("next day")
            .and_hms_opt(ACTIVE_START_HOUR, 0, 0)
            .expect("7am")
    } else {
        now.date_naive()
            .and_hms_opt(now.hour() + 1, 0, 0)
            .expect("next hour")
    };
    next.and_local_timezone(New_York)
        .single()
        .expect("7am and the later hours are not DST transitions")
}

/// Wake for the next X check, or at midnight when that comes first, so the finished day is stored without an API call.
fn next_wake(now: DateTime<Tz>) -> DateTime<Tz> {
    let fetch_at = next_check(now);
    let midnight = now
        .date_naive()
        .succ_opt()
        .expect("next day")
        .and_hms_opt(0, 0, 0)
        .expect("midnight")
        .and_local_timezone(New_York)
        .single()
        .expect("midnight is not a DST transition");
    if midnight < fetch_at { midnight } else { fetch_at }
}

/// Background wake. Overnight collection checks every hour. The device still uses `next_check`.
fn next_collect(now: DateTime<Tz>, overnight: bool) -> DateTime<Tz> {
    if !overnight {
        return next_wake(now);
    }
    let next = if now.hour() == 23 {
        now.date_naive()
            .succ_opt()
            .expect("next day")
            .and_hms_opt(0, 0, 0)
            .expect("midnight")
    } else {
        now.date_naive()
            .and_hms_opt(now.hour() + 1, 0, 0)
            .expect("next hour")
    };
    next.and_local_timezone(New_York)
        .single()
        .expect("next collect hour")
}

/// On unless `COLLECT_OVERNIGHT_DATA` is `0`, `false`, `no`, or `off`.
fn collect_overnight_enabled() -> bool {
    match std::env::var("COLLECT_OVERNIGHT_DATA") {
        Err(_) => true,
        Ok(value) => overnight_flag(&value),
    }
}

fn overnight_flag(value: &str) -> bool {
    !matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "0" | "false" | "no" | "off"
    )
}

const DEVICE_AFTER_FETCH_SECS: i64 = 90;

fn refresh_after(now: DateTime<Tz>, fetched_at: Option<DateTime<Tz>>) -> u64 {
    let ready = fetched_at.is_some_and(|fetched| {
        fetched.date_naive() == now.date_naive() && fetched.hour() == now.hour()
    });
    if !ready && now.hour() >= ACTIVE_START_HOUR {
        return 60;
    }
    let target = next_check(now) + chrono::Duration::seconds(DEVICE_AFTER_FETCH_SECS);
    (target - now).num_seconds().clamp(60, 18 * 3600) as u64
}

fn pause_until(now: DateTime<Tz>, next: DateTime<Tz>) -> std::time::Duration {
    (next - now)
        .to_std()
        .unwrap_or(std::time::Duration::from_secs(60))
        .max(std::time::Duration::from_secs(1))
}

#[derive(Clone, Serialize, Deserialize)]
struct DailyCount {
    date: String,
    unix: i64,
    followers: u64,
}

#[derive(Serialize, Deserialize)]
struct SavedFeed {
    fetched_unix: i64,
    account: AccountFeed,
    #[serde(default)]
    history: Vec<FollowerSample>,
    #[serde(default)]
    daily: Vec<DailyCount>,
    #[serde(default)]
    discord_posted: Option<i64>,
}

struct LoadedFeed {
    fetched_at: DateTime<Tz>,
    account: AccountFeed,
    history: Vec<FollowerSample>,
    daily: Vec<DailyCount>,
    discord_posted: Option<i64>,
}

fn daily_closes(daily: &[DailyCount]) -> Vec<crate::history::DailyClose> {
    daily
        .iter()
        .map(|row| crate::history::DailyClose {
            date: row.date.clone(),
            unix: row.unix,
            followers: row.followers,
        })
        .collect()
}

fn cache_path() -> String {
    "data/x-feed.json".to_string()
}

fn load_saved() -> Option<LoadedFeed> {
    let raw = std::fs::read_to_string(cache_path()).ok()?;
    let saved: SavedFeed = serde_json::from_str(&raw).ok()?;
    let fetched_at = DateTime::from_timestamp(saved.fetched_unix, 0)?.with_timezone(&New_York);
    let mut history = saved.history;
    record_sample(&mut history, fetched_at, saved.account.followers);
    let mut daily = saved.daily;
    record_daily_closes(&mut daily, &history, now_et().date_naive());
    write_counts(&history, &daily);
    crate::history::seed(
        &saved.account,
        fetched_at,
        &history
            .iter()
            .map(|sample| (sample.unix, sample.followers))
            .collect::<Vec<_>>(),
        &daily_closes(&daily),
    );
    Some(LoadedFeed {
        fetched_at,
        account: saved.account,
        history,
        daily,
        discord_posted: saved.discord_posted,
    })
}

fn save_feed(
    account: &AccountFeed,
    fetched_at: DateTime<Tz>,
    history: &[FollowerSample],
    daily: &[DailyCount],
    discord_posted: Option<i64>,
) {
    let saved = SavedFeed {
        fetched_unix: fetched_at.timestamp(),
        account: account.clone(),
        history: history.to_vec(),
        daily: daily.to_vec(),
        discord_posted,
    };
    let Ok(raw) = serde_json::to_string(&saved) else {
        return;
    };
    if std::fs::create_dir_all("data").is_err() {
        return;
    }
    let _ = std::fs::write(cache_path(), raw);
    write_counts(history, daily);
    crate::history::record_daily(&daily_closes(daily));
}

fn write_counts(history: &[FollowerSample], daily: &[DailyCount]) {
    let hourly: Vec<serde_json::Value> = history
        .iter()
        .filter_map(|sample| {
            let at = sample_time(sample.unix)?;
            Some(serde_json::json!({
                "unix": sample.unix,
                "followers": sample.followers,
                "at": at.format("%Y-%m-%d %H:%M").to_string(),
            }))
        })
        .collect();
    let body = serde_json::json!({
        "hourly": hourly,
        "daily": daily,
    });
    let Ok(raw) = serde_json::to_string_pretty(&body) else {
        return;
    };
    let _ = std::fs::write("data/counts.json", raw);
}

const DAILY_KEEP_DAYS: i64 = 31;

/// Copy the last follower count of each finished day into `daily`. Today stays hourly until midnight.
fn record_daily_closes(
    daily: &mut Vec<DailyCount>,
    history: &[FollowerSample],
    today: NaiveDate,
) -> bool {
    let mut changed = false;
    let mut last_on_day: Vec<(NaiveDate, i64, u64)> = Vec::new();
    for sample in history {
        let Some(at) = sample_time(sample.unix) else {
            continue;
        };
        let day = at.date_naive();
        if day >= today {
            continue;
        }
        if let Some(entry) = last_on_day.last_mut().filter(|entry| entry.0 == day) {
            *entry = (day, sample.unix, sample.followers);
        } else {
            last_on_day.push((day, sample.unix, sample.followers));
        }
    }
    for (day, unix, followers) in last_on_day {
        let date = day.format("%Y-%m-%d").to_string();
        if daily.iter().any(|row| row.date == date) {
            continue;
        }
        daily.push(DailyCount {
            date,
            unix,
            followers,
        });
        changed = true;
    }
    let cutoff = today - chrono::Duration::days(DAILY_KEEP_DAYS);
    let before = daily.len();
    daily.retain(|row| {
        NaiveDate::parse_from_str(&row.date, "%Y-%m-%d")
            .is_ok_and(|date| date >= cutoff)
    });
    daily.sort_by(|left, right| left.date.cmp(&right.date));
    changed || daily.len() != before
}

const DAY_SECS: i64 = 24 * 60 * 60;

fn record_sample(history: &mut Vec<FollowerSample>, at: DateTime<Tz>, followers: u64) {
    let stamp = at.timestamp();
    let already = history.iter().any(|sample| {
        sample_time(sample.unix).is_some_and(|saved| {
            saved.date_naive() == at.date_naive() && saved.hour() == at.hour()
        })
    });
    if !already {
        history.push(FollowerSample {
            unix: stamp,
            followers,
        });
    }
    let cutoff = stamp - 8 * DAY_SECS;
    history.retain(|sample| sample.unix >= cutoff);
    history.sort_by_key(|sample| sample.unix);
}

fn sample_time(unix: i64) -> Option<DateTime<Tz>> {
    DateTime::from_timestamp(unix, 0).map(|utc| utc.with_timezone(&New_York))
}

const HOURLY_BARS: usize = 8;
const DAILY_BARS: usize = 7;
const HEAT_DAYS: usize = 7;

/// Follower change since the previous reading, for each daytime reading in the last 24 hours.
/// The label is the clock time the later reading was stored. A gap stays on the chart.
fn hourly_changes(history: &[FollowerSample], now: DateTime<Tz>) -> (Vec<i64>, Vec<String>) {
    let start = now.timestamp() - DAY_SECS;
    let points: Vec<&FollowerSample> = history
        .iter()
        .filter(|sample| (start..=now.timestamp() + 60).contains(&sample.unix))
        .collect();
    let mut deltas = Vec::new();
    let mut labels = Vec::new();
    for pair in points.windows(2) {
        let Some(at) = sample_time(pair[1].unix) else {
            continue;
        };
        if at.hour() < ACTIVE_START_HOUR {
            continue;
        }
        deltas.push(pair[1].followers as i64 - pair[0].followers as i64);
        labels.push(reading_label(at));
    }
    if deltas.len() > HOURLY_BARS {
        let skip = deltas.len() - HOURLY_BARS;
        deltas.drain(0..skip);
        labels.drain(0..skip);
    }
    (deltas, labels)
}

struct HeatmapRow {
    label: String,
    gains: Vec<Option<i64>>,
    today: bool,
}

struct Heatmap {
    hours: Vec<u32>,
    rows: Vec<HeatmapRow>,
    best: Option<(u32, i64)>,
}

/// Follower gain by clock hour for the last week. The best hour is the largest gain.
fn best_hour_heatmap(history: &[FollowerSample], now: DateTime<Tz>) -> Heatmap {
    let earliest = now.date_naive() - chrono::Duration::days(HEAT_DAYS as i64 - 1);
    let mut cells: Vec<(NaiveDate, u32, i64)> = Vec::new();
    for pair in history.windows(2) {
        let gap = pair[1].unix - pair[0].unix;
        if !(45 * 60..100 * 60).contains(&gap) {
            continue;
        }
        let Some(at) = sample_time(pair[1].unix) else {
            continue;
        };
        if at.hour() < ACTIVE_START_HOUR {
            continue;
        }
        if at.date_naive() < earliest || at.date_naive() > now.date_naive() {
            continue;
        }
        cells.push((
            at.date_naive(),
            at.hour(),
            pair[1].followers as i64 - pair[0].followers as i64,
        ));
    }
    if cells.is_empty() {
        return Heatmap {
            hours: Vec::new(),
            rows: Vec::new(),
            best: None,
        };
    }
    let min_hour = cells.iter().map(|cell| cell.1).min().unwrap_or(0);
    let max_hour = cells.iter().map(|cell| cell.1).max().unwrap_or(0);
    let hours: Vec<u32> = (min_hour..=max_hour).collect();
    let mut days: Vec<NaiveDate> = cells.iter().map(|cell| cell.0).collect();
    days.sort();
    days.dedup();
    if days.len() > HEAT_DAYS {
        days.drain(0..days.len() - HEAT_DAYS);
    }
    let mut best: Option<(u32, i64)> = None;
    let rows = days
        .into_iter()
        .map(|day| {
            // None: that clock hour has no ~1h pair. Some(0): a real reading with no follower change.
            let gains = hours
                .iter()
                .map(|hour| {
                    let gain = cells.iter().rev().find_map(|cell| {
                        (cell.0 == day && cell.1 == *hour).then_some(cell.2)
                    });
                    if let Some(gain) = gain {
                        let replace = best.is_none_or(|(_, best_gain)| gain >= best_gain);
                        if replace {
                            best = Some((*hour, gain));
                        }
                    }
                    gain
                })
                .collect();
            HeatmapRow {
                label: weekday_label(day).to_string(),
                gains,
                today: day == now.date_naive(),
            }
        })
        .collect();
    Heatmap { hours, rows, best }
}

fn reading_label(at: DateTime<Tz>) -> String {
    let (clock, suffix) = match at.hour() {
        0 => (12, "am"),
        hour @ 1..=11 => (hour, "am"),
        12 => (12, "pm"),
        hour => (hour - 12, "pm"),
    };
    format!("{clock}:{:02}{suffix}", at.minute())
}

/// Close-to-close change for each day that follows the previous calendar day. At most seven bars.
fn daily_changes(history: &[FollowerSample], now: DateTime<Tz>) -> (Vec<i64>, Vec<&'static str>) {
    let mut last: Vec<(NaiveDate, u64)> = Vec::new();
    for sample in history {
        let Some(at) = sample_time(sample.unix) else {
            continue;
        };
        let day = at.date_naive();
        if let Some(entry) = last.last_mut().filter(|entry| entry.0 == day) {
            entry.1 = sample.followers;
        } else {
            last.push((day, sample.followers));
        }
    }
    let earliest = now.date_naive() - chrono::Duration::days(DAILY_BARS as i64 - 1);
    let mut deltas = Vec::new();
    let mut labels = Vec::new();
    for pair in last.windows(2) {
        let gap = (pair[1].0 - pair[0].0).num_days();
        if gap == 1 && pair[1].0 >= earliest {
            deltas.push(pair[1].1 as i64 - pair[0].1 as i64);
            labels.push(weekday_label(pair[1].0));
        }
    }
    if deltas.len() > DAILY_BARS {
        let skip = deltas.len() - DAILY_BARS;
        deltas.drain(0..skip);
        labels.drain(0..skip);
    }
    (deltas, labels)
}

fn weekday_label(day: NaiveDate) -> &'static str {
    match day.weekday() {
        Weekday::Mon => "Mon",
        Weekday::Tue => "Tue",
        Weekday::Wed => "Wed",
        Weekday::Thu => "Thu",
        Weekday::Fri => "Fri",
        Weekday::Sat => "Sat",
        Weekday::Sun => "Sun",
    }
}

fn paused_account() -> AccountFeed {
    AccountFeed {
        name: "Paused".to_string(),
        username: "example_user".to_string(),
        followers: 0,
        following: 0,
        posts: 0,
        lists: None,
        created_at: None,
        pinned_tweet_id: None,
        verified_type: None,
        tweets: vec![note_post(
            "X is checked once an hour from 7am until midnight Eastern. Saved posts stay on screen the rest of the time.",
        )],
    }
}

pub async fn get_feed_image(
    State(feed): State<SharedFeed>,
    Path(file): Path<String>,
) -> Response {
    let filename = file.strip_suffix(".png").unwrap_or(file.as_str());
    match feed.png(filename).await {
        Some(bytes) => ([(header::CONTENT_TYPE, "image/png")], bytes).into_response(),
        None => Response::builder()
            .status(axum::http::StatusCode::NOT_FOUND)
            .body(axum::body::Body::empty())
            .expect("404"),
    }
}

fn credentials() -> Option<(String, String)> {
    let username = std::env::var("X_USERNAME").unwrap_or_default();
    let username = username.trim().trim_start_matches('@');
    if username.is_empty()
        || username.len() > 15
        || !username
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        return None;
    }
    let token = bearer_token()?;
    Some((username.to_string(), token))
}

fn bearer_token() -> Option<String> {
    let from_env = std::env::var("X_BEARER_TOKEN").unwrap_or_default();
    let raw = if from_env.trim().is_empty() {
        token_file()?
    } else {
        from_env
    };
    let trimmed = raw.trim();
    let token = trimmed
        .strip_prefix("Bearer ")
        .or_else(|| trimmed.strip_prefix("bearer "))
        .unwrap_or(trimmed)
        .trim();
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

fn token_file() -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    std::fs::read_to_string(format!("{home}/.config/xapi/token")).ok()
}

fn missing_credentials() -> AccountFeed {
    AccountFeed {
        name: "Not configured".to_string(),
        username: "username".to_string(),
        followers: 0,
        following: 0,
        posts: 0,
        lists: None,
        created_at: None,
        pinned_tweet_id: None,
        verified_type: None,
        tweets: vec![note_post(
            "No bearer token in X_BEARER_TOKEN or ~/.config/xapi/token.",
        )],
    }
}

fn error_account(username: &str, error: &str) -> AccountFeed {
    AccountFeed {
        name: "X API".to_string(),
        username: username.to_string(),
        followers: 0,
        following: 0,
        posts: 0,
        lists: None,
        created_at: None,
        pinned_tweet_id: None,
        verified_type: None,
        tweets: vec![note_post(error)],
    }
}

fn note_post(text: impl Into<String>) -> Post {
    Post {
        text: text.into(),
        created_at: String::new(),
        likes: 0,
        reposts: 0,
        replies: 0,
        quotes: None,
        bookmarks: None,
        views: None,
        id: String::new(),
        conversation_id: None,
        kind: None,
        media_type: None,
        video_views: None,
        expanded_urls: None,
        url_link_clicks: None,
        profile_clicks: None,
    }
}

fn short_time(value: &str) -> String {
    DateTime::parse_from_rfc3339(value)
        .map(|time| {
            time.with_timezone(&New_York)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|_| {
            if value.len() >= 16 {
                format!("{} {}", &value[..10], &value[11..16])
            } else {
                value.to_string()
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn sample() -> AccountFeed {
        AccountFeed {
            name: "Example".to_string(),
            username: "example".to_string(),
            followers: 1200,
            following: 40,
            posts: 88,
            lists: Some(4),
            created_at: None,
            pinned_tweet_id: None,
            verified_type: None,
            tweets: vec![
                Post {
                    text: "First post about the launch".to_string(),
                    created_at: "2026-12-01T15:04:00.000Z".to_string(),
                    likes: 10,
                    reposts: 2,
                    replies: 1,
                    quotes: Some(1),
                    bookmarks: Some(2),
                    views: Some(100),
                    id: String::new(),
                    conversation_id: None,
                    kind: None,
                    media_type: None,
                    video_views: None,
                    expanded_urls: None,
                    url_link_clicks: None,
                    profile_clicks: None,
                },
                Post {
                    text: "Second post, a completely different sentence".to_string(),
                    created_at: "2026-12-02T08:00:00.000Z".to_string(),
                    likes: 3,
                    reposts: 0,
                    replies: 0,
                    quotes: Some(0),
                    bookmarks: None,
                    views: Some(40),
                    id: String::new(),
                    conversation_id: None,
                    kind: None,
                    media_type: None,
                    video_views: None,
                    expanded_urls: None,
                    url_link_clicks: None,
                    profile_clicks: None,
                },
            ],
        }
    }

    #[tokio::test]
    async fn cycles_two_posts_into_pngs() {
        let feed = FeedInner::fixed(sample());
        let (first, path) = feed.screen(800, 480).await;
        let (second, _) = feed.screen(800, 480).await;
        assert_ne!(first, second);
        assert!(path.ends_with(".png"));
        assert_eq!(first.len(), 14);

        let png = feed.png(&first).await.expect("stored png");
        assert!(png.len() <= 90_000, "png is {} bytes", png.len());
        let image = image::load_from_memory(&png).unwrap();
        assert_eq!((image.width(), image.height()), (800, 480));
        let other = feed.png(&second).await.expect("second png");
        assert_ne!(png.as_ref(), other.as_ref());
    }

    fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> DateTime<Tz> {
        New_York
            .with_ymd_and_hms(year, month, day, hour, minute, 0)
            .single()
            .expect("valid Eastern time")
    }

    #[test]
    fn post_time_is_eastern() {
        assert_eq!(short_time("2026-12-08T16:16:41.000Z"), "2026-12-08 11:16");
        assert_eq!(short_time("2026-12-08T01:23:42.000Z"), "2026-12-07 20:23");
    }

    #[test]
    fn fetches_once_per_hour_from_seven_until_midnight() {
        let seven = at(2026, 12, 8, 7, 5);
        assert!(should_fetch(seven, None));
        assert!(!should_fetch(at(2026, 12, 8, 7, 50), Some(seven)));
        assert!(should_fetch(at(2026, 12, 8, 8, 0), Some(seven)));
        assert!(should_fetch(at(2026, 12, 8, 23, 15), Some(at(2026, 12, 8, 22, 0))));
        assert!(!should_fetch(at(2026, 12, 8, 0, 10), None));
        assert!(!should_fetch(at(2026, 12, 8, 6, 59), None));
        let late = at(2026, 12, 8, 23, 40);
        assert!(!should_fetch(at(2026, 12, 9, 2, 0), Some(late)));
        assert!(should_fetch(at(2026, 12, 9, 7, 0), Some(late)));
    }

    #[test]
    fn overnight_collection_is_hourly_and_the_panel_still_sleeps() {
        let late = at(2026, 12, 8, 23, 40);
        let two = at(2026, 12, 9, 2, 0);
        assert!(should_fetch_with(two, Some(late), true));
        assert!(!should_fetch_with(at(2026, 12, 9, 2, 10), Some(two), true));
        assert!(!should_fetch_with(two, Some(late), false));
        assert_eq!(next_collect(at(2026, 12, 9, 2, 10), true), at(2026, 12, 9, 3, 0));
        assert_eq!(next_collect(at(2026, 12, 8, 23, 15), true), at(2026, 12, 9, 0, 0));
        assert_eq!(next_collect(at(2026, 12, 8, 23, 15), false), at(2026, 12, 9, 0, 0));
        assert_eq!(next_check(at(2026, 12, 9, 2, 10)), at(2026, 12, 9, 7, 0));
        let until_morning = refresh_after(at(2026, 12, 9, 2, 10), Some(two));
        assert!(until_morning > 3 * 3600, "panel woke after {until_morning}s");
        assert!(overnight_flag("true"));
        assert!(overnight_flag(""));
        assert!(!overnight_flag("false"));
        assert!(!overnight_flag(" OFF "));

        let mut history = Vec::new();
        record_sample(&mut history, at(2026, 12, 8, 23, 0), 100);
        record_sample(&mut history, at(2026, 12, 9, 4, 0), 140);
        record_sample(&mut history, at(2026, 12, 9, 5, 0), 150);
        record_sample(&mut history, at(2026, 12, 9, 7, 0), 170);
        record_sample(&mut history, at(2026, 12, 9, 8, 0), 180);
        let (deltas, labels) = hourly_changes(&history, at(2026, 12, 9, 8, 10));
        assert_eq!(labels, vec!["7:00am".to_string(), "8:00am".to_string()]);
        assert_eq!(deltas, vec![20, 10]);
    }

    #[test]
    fn follower_charts_use_hourly_and_daily_closes() {
        let mut history = Vec::new();
        record_sample(&mut history, at(2026, 12, 6, 22, 0), 5100);
        record_sample(&mut history, at(2026, 12, 7, 22, 0), 5120);
        record_sample(&mut history, at(2026, 12, 8, 8, 0), 5126);
        record_sample(&mut history, at(2026, 12, 8, 8, 30), 9999);
        record_sample(&mut history, at(2026, 12, 8, 9, 0), 5130);
        assert_eq!(history.len(), 4);
        assert_eq!(history[2].followers, 5126);

        let now = at(2026, 12, 8, 9, 10);
        assert_eq!(
            hourly_changes(&history, now),
            (
                vec![6, 4],
                vec!["8:00am".to_string(), "9:00am".to_string()]
            )
        );
        let (daily, labels) = daily_changes(&history, now);
        assert_eq!(daily, vec![20, 10]);
        assert_eq!(labels, vec!["Mon", "Tue"]);
    }

    #[test]
    fn daily_chart_keeps_seven_weekdays() {
        let mut history = Vec::new();
        for offset in 0..12 {
            let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap()
                + chrono::Duration::days(offset);
            record_sample(
                &mut history,
                at(day.year(), day.month(), day.day(), 22, 0),
                5000 + offset as u64 * 10,
            );
        }
        let now = at(2026, 12, 12, 21, 0);
        let (daily, labels) = daily_changes(&history, now);
        assert_eq!(daily.len(), 7);
        assert_eq!(
            labels,
            vec!["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]
        );
    }

    #[test]
    fn old_cache_without_new_stats_still_loads() {
        let raw = r#"{"fetched_unix":1796734802,"account":{"name":"N","username":"u","followers":5126,"following":39,"posts":549,"tweets":[{"text":"hi","created_at":"2026-12-08T10:35:51.000Z","likes":83,"reposts":5,"replies":10,"media_url":null}]}}"#;
        let saved: SavedFeed = serde_json::from_str(raw).unwrap();
        assert!(saved.history.is_empty());
        assert!(saved.account.lists.is_none());
        assert!(saved.account.tweets[0].views.is_none());
        assert!(saved.account.tweets[0].quotes.is_none());
        assert!(saved.account.tweets[0].bookmarks.is_none());
    }

    #[test]
    fn background_job_wakes_on_the_hour_and_sleeps_until_7am() {
        assert_eq!(next_check(at(2026, 12, 8, 6, 59)), at(2026, 12, 8, 7, 0));
        assert_eq!(next_check(at(2026, 12, 8, 0, 10)), at(2026, 12, 8, 7, 0));
        assert_eq!(next_check(at(2026, 12, 8, 7, 0)), at(2026, 12, 8, 8, 0));
        assert_eq!(next_check(at(2026, 12, 8, 15, 1)), at(2026, 12, 8, 16, 0));
        assert_eq!(next_check(at(2026, 12, 8, 23, 15)), at(2026, 12, 9, 7, 0));
        assert_eq!(next_wake(at(2026, 12, 8, 23, 15)), at(2026, 12, 9, 0, 0));
        assert_eq!(next_wake(at(2026, 12, 9, 0, 10)), at(2026, 12, 9, 7, 0));
        assert_eq!(next_wake(at(2026, 12, 8, 15, 1)), at(2026, 12, 8, 16, 0));
    }

    #[test]
    fn daily_close_keeps_a_month_and_waits_for_midnight() {
        let mut history = Vec::new();
        record_sample(&mut history, at(2026, 11, 1, 23, 0), 100);
        record_sample(&mut history, at(2026, 12, 7, 23, 0), 200);
        record_sample(&mut history, at(2026, 12, 8, 13, 0), 300);
        let mut daily = Vec::new();
        assert!(record_daily_closes(
            &mut daily,
            &history,
            at(2026, 12, 8, 13, 0).date_naive()
        ));
        assert_eq!(daily.len(), 1);
        assert_eq!(daily[0].date, "2026-12-07");
        assert_eq!(daily[0].followers, 200);
        assert!(!record_daily_closes(
            &mut daily,
            &history,
            at(2026, 12, 8, 13, 0).date_naive()
        ));
        let mut old = vec![DailyCount {
            date: "2026-10-01".to_string(),
            unix: 0,
            followers: 1,
        }];
        record_daily_closes(&mut old, &history, at(2026, 12, 9, 0, 5).date_naive());
        assert!(old.iter().all(|row| row.date != "2026-10-01"));
        assert!(old.iter().any(|row| row.date == "2026-12-08" && row.followers == 300));
    }

    #[test]
    fn charts_keep_eight_hours_and_the_best_hour() {
        let mut history = Vec::new();
        let mut followers = 5000_u64;
        for hour in 6_u32..=15 {
            followers += u64::from(hour);
            record_sample(&mut history, at(2026, 12, 8, hour, 0), followers);
        }
        let now = at(2026, 12, 8, 15, 10);
        let (deltas, labels) = hourly_changes(&history, now);
        assert_eq!(deltas.len(), 8);
        assert_eq!(
            labels,
            vec![
                "8:00am".to_string(),
                "9:00am".to_string(),
                "10:00am".to_string(),
                "11:00am".to_string(),
                "12:00pm".to_string(),
                "1:00pm".to_string(),
                "2:00pm".to_string(),
                "3:00pm".to_string(),
            ]
        );
        let heat = best_hour_heatmap(&history, now);
        assert_eq!(heat.best, Some((15, 15)));
        assert_eq!(heat.rows.len(), 1);
        assert!(daily_changes(&history, now).0.is_empty());
    }

    #[test]
    fn a_gap_keeps_the_later_reading_at_the_time_it_was_stored() {
        let mut history = Vec::new();
        record_sample(&mut history, at(2026, 12, 10, 17, 0), 6846);
        record_sample(&mut history, at(2026, 12, 10, 18, 0), 6860);
        history.push(FollowerSample {
            unix: at(2026, 12, 10, 20, 18).timestamp(),
            followers: 6897,
        });
        let (deltas, labels) = hourly_changes(&history, at(2026, 12, 10, 20, 27));
        assert_eq!(deltas, vec![14, 37]);
        assert_eq!(labels, vec!["6:00pm".to_string(), "8:18pm".to_string()]);
    }

    #[test]
    fn device_wakes_after_the_fetch_and_retries_a_missing_hour() {
        let noon = at(2026, 12, 8, 12, 0);
        assert_eq!(refresh_after(at(2026, 12, 8, 12, 5), Some(noon)), 3390);
        assert_eq!(refresh_after(at(2026, 12, 8, 12, 0), Some(at(2026, 12, 8, 11, 0))), 60);
        assert_eq!(refresh_after(at(2026, 12, 8, 11, 50), Some(at(2026, 12, 8, 11, 0))), 690);
        assert_eq!(
            refresh_after(at(2026, 12, 8, 2, 0), Some(at(2026, 12, 7, 23, 0))),
            5 * 3600 + 90
        );
    }
}
