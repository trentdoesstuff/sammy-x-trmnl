//! Long-term hourly history. The display still reads `data/x-feed.json`.
//! This file keeps every hourly X read so later hours are not discarded with the cache.
//!
//! Every instant is UTC Unix seconds. Eastern labels are computed only when something
//! is shown on the panel or in Discord.

use crate::feed::{AccountFeed, Post};
use chrono::{DateTime, NaiveDate, TimeZone};
use chrono_tz::{America::New_York, Tz};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;

const DB_FILE: &str = "data/history.sqlite";
const COUNTS_FILE: &str = "data/counts.json";

const SCHEMA: &str = "
PRAGMA foreign_keys = ON;
CREATE TABLE IF NOT EXISTS snapshots (
    id INTEGER PRIMARY KEY,
    fetched_unix INTEGER NOT NULL,
    hour_unix INTEGER NOT NULL,
    username TEXT NOT NULL,
    name TEXT NOT NULL,
    followers INTEGER NOT NULL,
    following INTEGER,
    posts INTEGER,
    lists INTEGER,
    full_read INTEGER NOT NULL DEFAULT 0,
    account_created_unix INTEGER,
    pinned_tweet_id TEXT,
    verified_type TEXT,
    UNIQUE (username, hour_unix)
);
CREATE TABLE IF NOT EXISTS post_reads (
    id INTEGER PRIMARY KEY,
    snapshot_id INTEGER NOT NULL REFERENCES snapshots(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    text TEXT NOT NULL,
    created_unix INTEGER NOT NULL,
    likes INTEGER NOT NULL,
    reposts INTEGER NOT NULL,
    replies INTEGER NOT NULL,
    quotes INTEGER,
    bookmarks INTEGER,
    views INTEGER,
    tweet_id TEXT,
    conversation_id TEXT,
    kind TEXT,
    media_type TEXT,
    video_views INTEGER,
    expanded_urls TEXT,
    url_link_clicks INTEGER,
    profile_clicks INTEGER,
    UNIQUE (snapshot_id, position)
);
CREATE INDEX IF NOT EXISTS post_reads_created_unix ON post_reads(created_unix);
CREATE TABLE IF NOT EXISTS daily_closes (
    day_unix INTEGER PRIMARY KEY,
    close_unix INTEGER NOT NULL,
    followers INTEGER NOT NULL
);
";

pub fn seed(
    account: &AccountFeed,
    fetched_at: DateTime<Tz>,
    samples: &[(i64, u64)],
    daily: &[DailyClose],
) {
    if let Err(error) = seed_at(Path::new(DB_FILE), Path::new(COUNTS_FILE), account, fetched_at, samples, daily)
    {
        crate::log_line(format!("Could not seed {DB_FILE}: {error}"));
    }
}

pub fn record_hourly(account: &AccountFeed, fetched_at: DateTime<Tz>) {
    if !is_real_account(account) {
        return;
    }
    if let Err(error) = record_hourly_at(Path::new(DB_FILE), account, fetched_at) {
        crate::log_line(format!("Could not record hourly snapshot in {DB_FILE}: {error}"));
    }
}

pub fn record_daily(daily: &[DailyClose]) {
    if let Err(error) = record_daily_at(Path::new(DB_FILE), daily) {
        crate::log_line(format!("Could not record daily closes in {DB_FILE}: {error}"));
    }
}

#[derive(Clone)]
pub struct DailyClose {
    pub date: String,
    pub unix: i64,
    pub followers: u64,
}

fn seed_at(
    db_path: &Path,
    counts_path: &Path,
    account: &AccountFeed,
    fetched_at: DateTime<Tz>,
    samples: &[(i64, u64)],
    daily: &[DailyClose],
) -> Result<(), String> {
    let conn = open(db_path)?;
    import_counts(&conn, counts_path, &account.username, &account.name)?;
    for (unix, followers) in samples {
        upsert_followers(&conn, &account.username, &account.name, *unix, *followers)?;
    }
    if is_real_account(account) {
        upsert_full(&conn, account, fetched_at)?;
    }
    record_daily_conn(&conn, daily)?;
    Ok(())
}

fn record_hourly_at(db_path: &Path, account: &AccountFeed, fetched_at: DateTime<Tz>) -> Result<(), String> {
    let conn = open(db_path)?;
    upsert_full(&conn, account, fetched_at)
}

fn record_daily_at(db_path: &Path, daily: &[DailyClose]) -> Result<(), String> {
    let conn = open(db_path)?;
    record_daily_conn(&conn, daily)
}

fn open(path: &Path) -> Result<Connection, String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
    }
    let conn = Connection::open(path).map_err(|error| error.to_string())?;
    migrate(&conn)?;
    conn.execute_batch(SCHEMA).map_err(|error| error.to_string())?;
    ensure_columns(&conn)?;
    Ok(conn)
}

/// Replace Eastern wall-clock columns with UTC Unix seconds. Fresh databases skip this.
fn migrate(conn: &Connection) -> Result<(), String> {
    let snapshots = column_names(conn, "snapshots")?;
    let posts = column_names(conn, "post_reads")?;
    let daily = column_names(conn, "daily_closes")?;
    let old_snapshots = snapshots.iter().any(|name| name == "fetched_et");
    let old_posts = posts.iter().any(|name| name == "created_at");
    let old_daily = daily.iter().any(|name| name == "et_date");
    if !old_snapshots && !old_posts && !old_daily {
        return Ok(());
    }

    conn.pragma_update(None, "foreign_keys", "OFF")
        .map_err(|error| error.to_string())?;
    let tx = conn.unchecked_transaction().map_err(|error| error.to_string())?;

    if old_snapshots {
        tx.execute_batch(
            "
            CREATE TABLE snapshots_utc (
                id INTEGER PRIMARY KEY,
                fetched_unix INTEGER NOT NULL,
                hour_unix INTEGER NOT NULL,
                username TEXT NOT NULL,
                name TEXT NOT NULL,
                followers INTEGER NOT NULL,
                following INTEGER,
                posts INTEGER,
                lists INTEGER,
                full_read INTEGER NOT NULL DEFAULT 0,
                UNIQUE (username, hour_unix)
            );
            INSERT INTO snapshots_utc (
                id, fetched_unix, hour_unix, username, name,
                followers, following, posts, lists, full_read
            )
            SELECT
                id, fetched_unix, (fetched_unix / 3600) * 3600, username, name,
                followers, following, posts, lists, full_read
            FROM snapshots;
            ",
        )
        .map_err(|error| error.to_string())?;
    }

    if old_posts {
        tx.execute_batch(
            "
            CREATE TABLE post_reads_utc (
                id INTEGER PRIMARY KEY,
                snapshot_id INTEGER NOT NULL REFERENCES snapshots(id) ON DELETE CASCADE,
                position INTEGER NOT NULL,
                text TEXT NOT NULL,
                created_unix INTEGER NOT NULL,
                likes INTEGER NOT NULL,
                reposts INTEGER NOT NULL,
                replies INTEGER NOT NULL,
                quotes INTEGER,
                bookmarks INTEGER,
                views INTEGER,
                UNIQUE (snapshot_id, position)
            );
            ",
        )
        .map_err(|error| error.to_string())?;
        let mut stmt = tx
            .prepare(
                "
                SELECT id, snapshot_id, position, text, created_at, likes, reposts, replies, quotes, bookmarks, views
                FROM post_reads
                ",
            )
            .map_err(|error| error.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, i64>(7)?,
                    row.get::<_, Option<i64>>(8)?,
                    row.get::<_, Option<i64>>(9)?,
                    row.get::<_, Option<i64>>(10)?,
                ))
            })
            .map_err(|error| error.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;
        drop(stmt);
        for (id, snapshot_id, position, text, created_at, likes, reposts, replies, quotes, bookmarks, views) in rows
        {
            let created = parse_unix(&created_at)?;
            tx.execute(
                "
                INSERT INTO post_reads_utc (
                    id, snapshot_id, position, text, created_unix,
                    likes, reposts, replies, quotes, bookmarks, views
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                ",
                params![
                    id,
                    snapshot_id,
                    position,
                    text,
                    created,
                    likes,
                    reposts,
                    replies,
                    quotes,
                    bookmarks,
                    views
                ],
            )
            .map_err(|error| error.to_string())?;
        }
    }

    if old_daily {
        tx.execute_batch(
            "
            CREATE TABLE daily_closes_utc (
                day_unix INTEGER PRIMARY KEY,
                close_unix INTEGER NOT NULL,
                followers INTEGER NOT NULL
            );
            ",
        )
        .map_err(|error| error.to_string())?;
        let mut stmt = tx
            .prepare("SELECT et_date, unix, followers FROM daily_closes")
            .map_err(|error| error.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })
            .map_err(|error| error.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;
        drop(stmt);
        for (date, unix, followers) in rows {
            tx.execute(
                "INSERT INTO daily_closes_utc (day_unix, close_unix, followers) VALUES (?1, ?2, ?3)",
                params![eastern_midnight_unix(&date)?, unix, followers],
            )
            .map_err(|error| error.to_string())?;
        }
    }

    if old_posts {
        tx.execute_batch("DROP TABLE post_reads; DROP INDEX IF EXISTS post_reads_created_at;")
            .map_err(|error| error.to_string())?;
    }
    if old_snapshots {
        tx.execute_batch("DROP TABLE snapshots;")
            .map_err(|error| error.to_string())?;
    }
    if old_daily {
        tx.execute_batch("DROP TABLE daily_closes;")
            .map_err(|error| error.to_string())?;
    }
    if old_snapshots {
        tx.execute_batch("ALTER TABLE snapshots_utc RENAME TO snapshots;")
            .map_err(|error| error.to_string())?;
    }
    if old_posts {
        tx.execute_batch("ALTER TABLE post_reads_utc RENAME TO post_reads;")
            .map_err(|error| error.to_string())?;
    }
    if old_daily {
        tx.execute_batch("ALTER TABLE daily_closes_utc RENAME TO daily_closes;")
            .map_err(|error| error.to_string())?;
    }
    tx.commit().map_err(|error| error.to_string())?;
    conn.pragma_update(None, "foreign_keys", "ON")
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn ensure_columns(conn: &Connection) -> Result<(), String> {
    for (table, name, decl) in [
        ("snapshots", "account_created_unix", "INTEGER"),
        ("snapshots", "pinned_tweet_id", "TEXT"),
        ("snapshots", "verified_type", "TEXT"),
        ("post_reads", "tweet_id", "TEXT"),
        ("post_reads", "conversation_id", "TEXT"),
        ("post_reads", "kind", "TEXT"),
        ("post_reads", "media_type", "TEXT"),
        ("post_reads", "video_views", "INTEGER"),
        ("post_reads", "expanded_urls", "TEXT"),
        ("post_reads", "url_link_clicks", "INTEGER"),
        ("post_reads", "profile_clicks", "INTEGER"),
    ] {
        let columns = column_names(conn, table)?;
        if columns.iter().any(|column| column == name) {
            continue;
        }
        conn.execute(&format!("ALTER TABLE {table} ADD COLUMN {name} {decl}"), [])
            .map_err(|error| error.to_string())?;
    }
    conn.execute_batch("CREATE INDEX IF NOT EXISTS post_reads_tweet_id ON post_reads(tweet_id);")
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn column_names(conn: &Connection, table: &str) -> Result<Vec<String>, String> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(|error| error.to_string())?;
    let names = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|error| error.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    Ok(names)
}

fn import_counts(conn: &Connection, path: &Path, username: &str, name: &str) -> Result<(), String> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Ok(());
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return Ok(());
    };
    if let Some(rows) = value.get("hourly").and_then(|item| item.as_array()) {
        for row in rows {
            let Some(unix) = row.get("unix").and_then(|item| item.as_i64()) else {
                continue;
            };
            let Some(followers) = row.get("followers").and_then(|item| item.as_u64()) else {
                continue;
            };
            upsert_followers(conn, username, name, unix, followers)?;
        }
    }
    if let Some(rows) = value.get("daily").and_then(|item| item.as_array()) {
        let daily: Vec<DailyClose> = rows
            .iter()
            .filter_map(|row| {
                Some(DailyClose {
                    date: row.get("date")?.as_str()?.to_string(),
                    unix: row.get("unix")?.as_i64()?,
                    followers: row.get("followers")?.as_u64()?,
                })
            })
            .collect();
        record_daily_conn(conn, &daily)?;
    }
    Ok(())
}

fn upsert_followers(
    conn: &Connection,
    username: &str,
    name: &str,
    unix: i64,
    followers: u64,
) -> Result<(), String> {
    let hour = hour_unix(unix);
    if existing_snapshot(conn, username, hour)?.is_some() {
        return Ok(());
    }
    conn.execute(
        "
        INSERT INTO snapshots (
            fetched_unix, hour_unix, username, name, followers, full_read
        ) VALUES (?1, ?2, ?3, ?4, ?5, 0)
        ",
        params![unix, hour, username, name, followers as i64],
    )
    .map_err(|error| error.to_string())?;
    Ok(())
}

fn upsert_full(conn: &Connection, account: &AccountFeed, at: DateTime<Tz>) -> Result<(), String> {
    let fetched = at.timestamp();
    let hour = hour_unix(fetched);
    let snapshot_id = if let Some((id, _)) = existing_snapshot(conn, &account.username, hour)? {
        conn.execute(
            "
            UPDATE snapshots
            SET fetched_unix = ?1, name = ?2, followers = ?3,
                following = ?4, posts = ?5, lists = ?6, full_read = 1,
                account_created_unix = ?7, pinned_tweet_id = ?8, verified_type = ?9
            WHERE id = ?10
            ",
            params![
                fetched,
                account.name,
                account.followers as i64,
                account.following as i64,
                account.posts as i64,
                account.lists.map(|value| value as i64),
                account_created_unix(account),
                account.pinned_tweet_id,
                account.verified_type,
                id,
            ],
        )
        .map_err(|error| error.to_string())?;
        conn.execute("DELETE FROM post_reads WHERE snapshot_id = ?1", params![id])
            .map_err(|error| error.to_string())?;
        id
    } else {
        conn.execute(
            "
            INSERT INTO snapshots (
                fetched_unix, hour_unix, username, name,
                followers, following, posts, lists, full_read,
                account_created_unix, pinned_tweet_id, verified_type
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 1, ?9, ?10, ?11)
            ",
            params![
                fetched,
                hour,
                account.username,
                account.name,
                account.followers as i64,
                account.following as i64,
                account.posts as i64,
                account.lists.map(|value| value as i64),
                account_created_unix(account),
                account.pinned_tweet_id,
                account.verified_type,
            ],
        )
        .map_err(|error| error.to_string())?;
        conn.last_insert_rowid()
    };
    insert_posts(conn, snapshot_id, &account.tweets)?;
    Ok(())
}

fn insert_posts(conn: &Connection, snapshot_id: i64, posts: &[Post]) -> Result<(), String> {
    for (position, post) in posts.iter().enumerate() {
        conn.execute(
            "
            INSERT INTO post_reads (
                snapshot_id, position, text, created_unix, likes, reposts, replies, quotes, bookmarks, views,
                tweet_id, conversation_id, kind, media_type, video_views, expanded_urls, url_link_clicks, profile_clicks
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
            ",
            params![
                snapshot_id,
                position as i64,
                post.text,
                parse_unix(&post.created_at)?,
                post.likes as i64,
                post.reposts as i64,
                post.replies as i64,
                post.quotes.map(|value| value as i64),
                post.bookmarks.map(|value| value as i64),
                post.views.map(|value| value as i64),
                optional_text(&post.id),
                post.conversation_id,
                post.kind,
                post.media_type,
                post.video_views.map(|value| value as i64),
                post.expanded_urls,
                post.url_link_clicks.map(|value| value as i64),
                post.profile_clicks.map(|value| value as i64),
            ],
        )
        .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn record_daily_conn(conn: &Connection, daily: &[DailyClose]) -> Result<(), String> {
    for row in daily {
        conn.execute(
            "
            INSERT INTO daily_closes (day_unix, close_unix, followers)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(day_unix) DO NOTHING
            ",
            params![eastern_midnight_unix(&row.date)?, row.unix, row.followers as i64],
        )
        .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn existing_snapshot(conn: &Connection, username: &str, hour: i64) -> Result<Option<(i64, bool)>, String> {
    conn.query_row(
        "
        SELECT id, full_read FROM snapshots
        WHERE username = ?1 AND hour_unix = ?2
        ",
        params![username, hour],
        |row| Ok((row.get(0)?, row.get::<_, i64>(1)? == 1)),
    )
    .optional()
    .map_err(|error| error.to_string())
}

/// UTC instant of the clock hour that contains `unix`.
fn hour_unix(unix: i64) -> i64 {
    unix.div_euclid(3600) * 3600
}

/// UTC instant of 00:00 America/New_York on `date` (`YYYY-MM-DD`).
fn eastern_midnight_unix(date: &str) -> Result<i64, String> {
    let date = NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map_err(|_| format!("daily close date {date} is not YYYY-MM-DD"))?;
    let midnight = date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| format!("daily close date {date} has no midnight"))?;
    New_York
        .from_local_datetime(&midnight)
        .single()
        .map(|at| at.timestamp())
        .ok_or_else(|| format!("daily close date {date} has no midnight"))
}

fn account_created_unix(account: &AccountFeed) -> Option<i64> {
    let created = account.created_at.as_deref()?;
    parse_unix(created).ok()
}

fn optional_text(value: &str) -> Option<&str> {
    if value.is_empty() { None } else { Some(value) }
}

fn parse_unix(created_at: &str) -> Result<i64, String> {
    DateTime::parse_from_rfc3339(created_at)
        .map(|at| at.timestamp())
        .map_err(|_| format!("post time {created_at} is not RFC3339"))
}

fn is_real_account(account: &AccountFeed) -> bool {
    !matches!(account.name.as_str(), "Paused" | "Not configured" | "X API")
}

#[cfg(test)]
fn temp_db() -> (std::path::PathBuf, std::path::PathBuf) {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("trmnl-history-{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    (dir.join("history.sqlite"), dir.join("counts.json"))
}

#[cfg(test)]
fn sample_account(followers: u64) -> AccountFeed {
    AccountFeed {
        name: "Example".to_string(),
        username: "example".to_string(),
        followers,
        following: 10,
        posts: 4,
        lists: Some(2),
        created_at: Some("2020-01-02T03:04:05.000Z".to_string()),
        pinned_tweet_id: Some("7".to_string()),
        verified_type: Some("blue".to_string()),
        tweets: vec![Post {
            text: "Hello".to_string(),
            created_at: "2026-12-08T15:00:00.000Z".to_string(),
            likes: 3,
            reposts: 1,
            replies: 0,
            quotes: Some(0),
            bookmarks: Some(1),
            views: Some(20),
            id: "42".to_string(),
            conversation_id: Some("42".to_string()),
            kind: Some("quote".to_string()),
            media_type: Some("video".to_string()),
            video_views: Some(80),
            expanded_urls: Some("https://example.com/a".to_string()),
            url_link_clicks: Some(4),
            profile_clicks: Some(2),
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn at(hour: u32) -> DateTime<Tz> {
        New_York
            .with_ymd_and_hms(2026, 12, 8, hour, 5, 0)
            .single()
            .unwrap()
    }

    #[test]
    fn hourly_reads_stay_and_a_later_full_read_replaces_a_seed() {
        let (db, counts) = temp_db();
        let early = at(8);
        std::fs::write(
            &counts,
            format!(
                r#"{{"hourly":[{{"unix":{},"followers":100,"at":"2026-12-08 08:05"}}],"daily":[{{"date":"2026-12-07","unix":1,"followers":90}}]}}"#,
                early.timestamp()
            ),
        )
        .unwrap();
        let account = sample_account(120);
        seed_at(
            &db,
            &counts,
            &account,
            at(9),
            &[(at(9).timestamp(), 110)],
            &[DailyClose {
                date: "2026-12-08".to_string(),
                unix: at(9).timestamp(),
                followers: 120,
            }],
        )
        .unwrap();

        let mut full = sample_account(130);
        full.tweets[0].likes = 9;
        record_hourly_at(&db, &full, at(8)).unwrap();
        record_hourly_at(&db, &full, at(8)).unwrap();

        let conn = Connection::open(&db).unwrap();
        let columns = column_names(&conn, "snapshots").unwrap();
        assert!(!columns.iter().any(|name| name == "fetched_et" || name == "et_date" || name == "et_hour"));
        let snapshots: i64 = conn
            .query_row("SELECT COUNT(*) FROM snapshots", [], |row| row.get(0))
            .unwrap();
        assert_eq!(snapshots, 2);
        let hour = hour_unix(early.timestamp());
        let (followers, full_read, fetched): (i64, i64, i64) = conn
            .query_row(
                "SELECT followers, full_read, fetched_unix FROM snapshots WHERE hour_unix = ?1",
                params![hour],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!((followers, full_read), (130, 1));
        assert_eq!(fetched, early.timestamp());
        assert_eq!(Utc.timestamp_opt(hour, 0).unwrap().format("%H").to_string(), "13");
        let created: i64 = conn
            .query_row(
                "SELECT created_unix FROM post_reads WHERE snapshot_id = (SELECT id FROM snapshots WHERE hour_unix = ?1)",
                params![hour],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(created, parse_unix("2026-12-08T15:00:00.000Z").unwrap());
        let posts: i64 = conn
            .query_row("SELECT COUNT(*) FROM post_reads", [], |row| row.get(0))
            .unwrap();
        assert_eq!(posts, 2);
        let (likes, tweet_id, kind, urls, clicks, video_views): (i64, String, String, String, i64, i64) = conn
            .query_row(
                "
                SELECT likes, tweet_id, kind, expanded_urls, url_link_clicks, video_views
                FROM post_reads
                WHERE snapshot_id = (SELECT id FROM snapshots WHERE hour_unix = ?1)
                ",
                params![hour],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?)),
            )
            .unwrap();
        assert_eq!(likes, 9);
        assert_eq!(tweet_id, "42");
        assert_eq!(kind, "quote");
        assert_eq!(urls, "https://example.com/a");
        assert_eq!((clicks, video_views), (4, 80));
        let (pinned, verified, created_account): (String, String, i64) = conn
            .query_row(
                "SELECT pinned_tweet_id, verified_type, account_created_unix FROM snapshots WHERE hour_unix = ?1",
                params![hour],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(pinned, "7");
        assert_eq!(verified, "blue");
        assert_eq!(created_account, parse_unix("2020-01-02T03:04:05.000Z").unwrap());
        let closes: i64 = conn
            .query_row("SELECT COUNT(*) FROM daily_closes", [], |row| row.get(0))
            .unwrap();
        assert_eq!(closes, 2);
        record_daily_at(
            &db,
            &[DailyClose {
                date: "2026-12-07".to_string(),
                unix: 99,
                followers: 1,
            }],
        )
        .unwrap();
        let kept: i64 = conn
            .query_row(
                "SELECT followers FROM daily_closes WHERE day_unix = ?1",
                params![eastern_midnight_unix("2026-12-07").unwrap()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(kept, 90);
        let _ = std::fs::remove_dir_all(db.parent().unwrap());
    }

    #[test]
    fn eastern_wall_clock_columns_become_utc_unix() {
        let (db, _) = temp_db();
        let setup = Connection::open(&db).unwrap();
        setup
            .execute_batch(
                "
                CREATE TABLE snapshots (
                    id INTEGER PRIMARY KEY,
                    fetched_unix INTEGER NOT NULL,
                    fetched_et TEXT NOT NULL,
                    et_date TEXT NOT NULL,
                    et_hour INTEGER NOT NULL,
                    username TEXT NOT NULL,
                    name TEXT NOT NULL,
                    followers INTEGER NOT NULL,
                    following INTEGER,
                    posts INTEGER,
                    lists INTEGER,
                    full_read INTEGER NOT NULL DEFAULT 0,
                    UNIQUE (username, et_date, et_hour)
                );
                CREATE TABLE post_reads (
                    id INTEGER PRIMARY KEY,
                    snapshot_id INTEGER NOT NULL REFERENCES snapshots(id) ON DELETE CASCADE,
                    position INTEGER NOT NULL,
                    text TEXT NOT NULL,
                    created_at TEXT NOT NULL,
                    likes INTEGER NOT NULL,
                    reposts INTEGER NOT NULL,
                    replies INTEGER NOT NULL,
                    quotes INTEGER,
                    bookmarks INTEGER,
                    views INTEGER,
                    UNIQUE (snapshot_id, position)
                );
                CREATE INDEX post_reads_created_at ON post_reads(created_at);
                CREATE TABLE daily_closes (
                    et_date TEXT PRIMARY KEY,
                    unix INTEGER NOT NULL,
                    followers INTEGER NOT NULL
                );
                INSERT INTO snapshots (
                    id, fetched_unix, fetched_et, et_date, et_hour, username, name, followers, full_read
                ) VALUES (
                    1, 1796734802, '2026-12-08 08:00:02', '2026-12-08', 8, 'example', 'Example', 5126, 0
                );
                INSERT INTO post_reads (
                    snapshot_id, position, text, created_at, likes, reposts, replies
                ) VALUES (
                    1, 0, 'Hello', '2026-12-08T16:16:41.000Z', 3, 1, 0
                );
                INSERT INTO daily_closes (et_date, unix, followers) VALUES ('2026-12-08', 1796788803, 5656);
                ",
            )
            .unwrap();
        drop(setup);

        let conn = open(&db).unwrap();
        let snapshot_columns = column_names(&conn, "snapshots").unwrap();
        assert_eq!(
            snapshot_columns,
            vec![
                "id",
                "fetched_unix",
                "hour_unix",
                "username",
                "name",
                "followers",
                "following",
                "posts",
                "lists",
                "full_read",
                "account_created_unix",
                "pinned_tweet_id",
                "verified_type",
            ]
        );
        let post_columns = column_names(&conn, "post_reads").unwrap();
        assert!(post_columns.iter().any(|name| name == "tweet_id"));
        assert!(post_columns.iter().any(|name| name == "url_link_clicks"));
        let (fetched, hour, followers): (i64, i64, i64) = conn
            .query_row(
                "SELECT fetched_unix, hour_unix, followers FROM snapshots",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!((fetched, hour, followers), (1796734802, 1796734800, 5126));
        let created: i64 = conn
            .query_row("SELECT created_unix FROM post_reads", [], |row| row.get(0))
            .unwrap();
        assert_eq!(created, parse_unix("2026-12-08T16:16:41.000Z").unwrap());
        let (day, close, daily_followers): (i64, i64, i64) = conn
            .query_row(
                "SELECT day_unix, close_unix, followers FROM daily_closes",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(day, eastern_midnight_unix("2026-12-08").unwrap());
        assert_eq!((close, daily_followers), (1796788803, 5656));
        assert_eq!(
            Utc.timestamp_opt(hour, 0).unwrap().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            "2026-12-08T13:00:00Z"
        );
        assert_eq!(
            Utc.timestamp_opt(day, 0).unwrap().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            "2026-12-08T05:00:00Z"
        );
        let _ = std::fs::remove_dir_all(db.parent().unwrap());
    }
}
