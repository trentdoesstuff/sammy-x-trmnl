# SQLite cheatsheet

History lives in `data/history.sqlite`. That directory is gitignored. After the login agent is installed, `data` is a link to `~/Library/Application Support/trmnl-server/data`, which is where the service actually writes. The server opens the file when it writes an hourly read, then closes it, so you can query it while the server is running.

Overnight hours (midnight through 6:59am Eastern) are collected unless `COLLECT_OVERNIGHT_DATA` is `false`, `0`, `no`, or `off`. The panel still sleeps until 7:00am. Unset means overnight collection is on.

Times are UTC Unix seconds. `localtime` below uses this Mac's zone, which is Eastern.

```bash
sqlite3 data/history.sqlite
```

```sql
.headers on
.mode column
.tables
.schema snapshots
.quit
```

One query from the shell:

```bash
sqlite3 -header -column data/history.sqlite "SELECT COUNT(*) FROM snapshots;"
```

## Tables

`snapshots` is one row per account per hour. `hour_unix` is the UTC start of that hour. `full_read` is `1` after a live X fetch and `0` for a followers-only row seeded from the old JSON files.

`post_reads` is each post returned with that snapshot. The same `tweet_id` repeats every hour the post is still in the latest 10, so you can follow likes, bookmarks, and impressions over time. `kind` is `original`, `quote`, `reply`, or `repost`. `url_link_clicks` and `profile_clicks` stay empty unless `X_ORGANIC_METRICS=1` and the token is allowed to read them.

`daily_closes` is the first follower total stored for a finished Eastern day. `day_unix` is midnight Eastern, stored as a UTC instant.

## Latest hours

```sql
SELECT datetime(hour_unix, 'unixepoch', 'localtime') AS hour_et,
       followers,
       following,
       posts,
       lists,
       full_read
FROM snapshots
ORDER BY hour_unix DESC
LIMIT 12;
```

## Follower change by hour

```sql
SELECT datetime(hour_unix, 'unixepoch', 'localtime') AS hour_et,
       followers,
       followers - LAG(followers) OVER (ORDER BY hour_unix) AS gained
FROM snapshots
WHERE username = 'sammyisredhead'
ORDER BY hour_unix;
```

## Open the post on X

`tweet_id` is the public status id. The account name is `snapshots.username`.

```text
https://x.com/USERNAME/status/TWEET_ID
```

```sql
SELECT 'https://x.com/' || s.username || '/status/' || p.tweet_id AS url,
       substr(p.text, 1, 80) AS text
FROM post_reads p
JOIN snapshots s ON s.id = p.snapshot_id
WHERE p.tweet_id IS NOT NULL
GROUP BY p.tweet_id;
```

## One post across hours

```sql
SELECT datetime(s.hour_unix, 'unixepoch', 'localtime') AS hour_et,
       p.likes,
       p.bookmarks,
       p.views,
       p.reposts,
       p.replies
FROM post_reads p
JOIN snapshots s ON s.id = p.snapshot_id
WHERE p.tweet_id = 'TWEET_ID'
ORDER BY s.hour_unix;
```

## Daily closes

```sql
SELECT datetime(day_unix, 'unixepoch', 'localtime') AS day_et,
       datetime(close_unix, 'unixepoch', 'localtime') AS closed_et,
       followers
FROM daily_closes
ORDER BY day_unix;
```
