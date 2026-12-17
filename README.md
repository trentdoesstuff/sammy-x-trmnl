# TRMNL X server

Local server for an 800×480 e-ink panel. It reads an X account at most once an hour and keeps that history in `data/history.sqlite`. The folder is gitignored. Query recipes are in [docs/sqlite.md](docs/sqlite.md).

## Configuration

The server looks for its settings in the environment, and reads two more from files in `~/.config`:

- `X_USERNAME` — the X account handle to track (no leading `@`). Required; there is no default account.
- `X_BEARER_TOKEN` — X API v2 bearer token. If unset, the server reads the token from `~/.config/xapi/token` (with or without a `Bearer ` prefix).
- Discord webhook — read from `~/.config/discord/webhooks`, a file mapping a key to a webhook URL (key `testing_server_general_webhook`).
- `X_ORGANIC_METRICS` — any non-empty / `true` value requests organic (non-public) metrics.
- `COLLECT_OVERNIGHT_DATA` — collect X reads overnight.

See `.env.example` for a template.

## Run it

A `cargo run` in a terminal dies when that session ends. That is what stopped the server on Dec 10: no panic, the process was killed from outside while it waited for 7:00pm.

Install it as a macOS login agent. It starts at login and keeps running after the terminal closes. macOS does not let a login agent read `Documents`, so the program and the database live outside the repo.

The database used to be a real folder at `data/` in this repo. The install moved that folder to `~/Library/Application Support/trmnl-server/data`. Nothing was copied or deleted. `history.sqlite` there is the same file, and the logs are beside it: `data/server.log` for the server, `data/launchd.log` for anything it prints outside that file.

`data` in the repo is only a symlink, so `sqlite3 data/history.sqlite` from the repo still opens it. The install creates the link. To put it back by hand, from the repo root, after the real folder already lives in Application Support:

```bash
ln -s "$HOME/Library/Application Support/trmnl-server/data" data
```

```bash
sh scripts/install-service.sh
```

Run that again after a code change. It rebuilds the release binary, copies it into `~/Library/Application Support/trmnl-server`, and restarts the agent.

Start it after a stop:

```bash
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/com.trentdoesstuff.trmnl-server.plist
```

Stop it:

```bash
launchctl bootout gui/$(id -u)/com.trentdoesstuff.trmnl-server
```

A stop sends SIGTERM. The server writes `stopping after SIGTERM` to `data/server.log` and exits 0. The same line is written for SIGINT and SIGHUP. A clean exit stays stopped: the agent does not start the process again. The plist is still in `~/Library/LaunchAgents`, so the next login loads it again. To keep it from coming back at login, disable it before the stop:

```bash
launchctl disable gui/$(id -u)/com.trentdoesstuff.trmnl-server
launchctl bootout gui/$(id -u)/com.trentdoesstuff.trmnl-server
```

`sh scripts/install-service.sh` enables it again.

A crash is different. A panic is written to `data/server.log`, the process exits nonzero, and the agent starts it again after about 10 seconds. `kill -9` leaves no line, because the process never runs the stop hook, and the agent treats that as a crash and starts it again.

```bash
tail -f data/server.log
```

## Open a stored post

Each row in `post_reads` has a `tweet_id`. That id is the public status id, so the post is:

```text
https://x.com/USERNAME/status/TWEET_ID
```

`USERNAME` is `snapshots.username` for that row. For this account a stored id opens as `https://x.com/example_user/status/TWEET_ID`.

```sql
SELECT 'https://x.com/' || s.username || '/status/' || p.tweet_id AS url,
       substr(p.text, 1, 80) AS text
FROM post_reads p
JOIN snapshots s ON s.id = p.snapshot_id
WHERE p.tweet_id IS NOT NULL
GROUP BY p.tweet_id;
```

The same `tweet_id` repeats once per hour while the post is still in the latest 10. Compare those rows to see views and likes over time, then open the URL to see the post itself.

## Notes for later analysis

Hour of day has a first hint below. The other checks stay parked. There is no separate trends table. A trend is rows from one table compared on a different key.

When this is picked up, each claim should show which rows were compared, why that cut was used, and what result would have made the claim fail. A follower spike gets tied to the hour and to the posts stored in that window, with the status URL, before it is called a day effect or a content effect.

Three checks, in the order the data becomes usable:

1. **Hour of day.** Average the follower change by clock hour from `snapshots`. One similar day is a hint. Three similar days is a pattern. Overnight hours are part of this. The first pass is the hint below. It is not a pattern.
2. **Post and reply.** For each `tweet_id`, read views and likes across the hours it was stored. Group those rows by `conversation_id`. A reply that gains views next to its original is the one to keep. A curve that stops means the post left the latest 10, not that the post died.
3. **Day of week.** After several weeks of `daily_closes`, subtract each close from the one before it and group by weekday. A month or a season needs months of closes.

**Angles to keep.** These stay parked with the checks above.

1. **Content type.** A personal post and a pro-America post can both draw traction. They cannot be separated from the hour alone. The stored `text` at that hour has to be read first.
2. **Who is online.** A clock hour can look strong because that audience is on X then. Monday around 3:00pm ET is the example. Hour of day and content type are both in the claim, or the claim waits.
3. **Before the text was stored.** An early hour can have a follower row and no post body. Thursday 11 December 2026 at 2:00pm and 10:00pm ET are the examples. If `post_reads` has no text for that hour, the public timeline is the fallback.

**Sentiment, when it is run.** One score per `tweet_id`, using the stored `text`. Hourly copies are the same text and are not scored again. Originals and replies are scored the same way, then kept apart with `kind`.

Use a public model trained on tweets. It returns three probabilities that sum to 1: negative, neutral, and positive. The label is the highest probability. Keep casing and emoji. Do not train or hand-tune the cutoff on this account.

Join each label to that post's view change over the hours it was stored. A label counts only once it has at least 15 posts. A negative label with a higher view gain is a real result. Positive versus negative is not post quality.

Repeated wording is a separate pass. Turn each stored text into a vector and group the near matches. Same text, different parameter. It waits until the sentiment scores have something to sit next to.

### Hour-of-day hint, 11–16 December 2026

Run on 17 December 2026 from `data/history.sqlite`. No weekday split, no season split, and no sentiment score.

**Rows.** The six ET dates 11–16 December, midnight to midnight. That is 144 `snapshots` rows, every one `full_read = 1`, one per clock hour. Each score uses a pair of consecutive snapshots. All 144 gaps fell in 45–100 minutes, so none were dropped. The earlier row of the midnight pair is 10 December 11:00pm, which is outside the six days and is only there so the midnight change has a start. December 8, 9, 10, and 17 are out of the average: 8 and 9 have no overnight, 10 is missing 7pm (the 6:00pm–8:18pm gap, so 7, 8, and 9pm are not hour-sized), and 17 was still open.

**Score.** For each pair, follower change is the later `followers` minus the earlier one. The clock hour is the America/New_York hour of the later snapshot. The hour score is the unweighted mean of those six changes, one per date. The leave-Monday-out score is the same mean on the other five dates.

**Result.** On all six days the highest hours are 5pm (mean +12.2) and 6pm (mean +9.8). Drop Monday 14 December and those fall to +6.8 and +3.4. The highest leave-Monday-out hour is midnight (+8.6), then 10am (+7.8). Monday’s own 4pm, 5pm, and 6pm readings are +38, +39, and +42. The other five days at those same hours are at most +5, +10, and +7. Monday noon through 6pm (clock hours 12–18, the span from 11am to 6pm) sums to +171. The other five days, in date order, sum to +37, +18, +19, +55, and +19. Tuesday 15 December gained +216 followers that day, close to Monday’s +301, but only +23 of it fell in the 4pm through 7pm readings (clock hours 16–19). The afternoon shape does not travel with the size of the day.

**Tied posts, not a content claim.** A spike is tied to the rows stored in that window before anyone calls it a content effect. This does not do that call. Content type stays parked. During the Monday jump, the latest 10 included `2132525531048595894`, first stored at the 1pm snapshot (997 views, 117 likes) and still there at 7pm (33,623 views, 1,713 likes). Open it as `https://x.com/example_user/status/2132525531048595894` (the live handle is `snapshots.username` on that row). A second original, `2132584023348089314`, enters at the 5pm snapshot. The 4pm follower reading (+38) is before that second post exists. No text was classified.

**What would falsify this.** The “Monday skews the average” claim fails if another of these six days has 4pm–6pm readings in Monday’s range (about +38 to +42), or if a second day sums near +171 from noon through 6pm. Neither happened. The “late afternoon is the strong part of the day” claim fails because, without Monday, 4pm–6pm is not above midnight or 10am. That claim is rejected. Three similar days would be a pattern. Here five similar days are flat and one day is the whole lift, so this stays a hint.
