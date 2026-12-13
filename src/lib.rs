use std::io::Write;

mod discord;
mod display;
mod feed;
mod history;
mod layout;
mod sample_image;
mod setup;
mod x_api;

use axum::routing::get;
use axum::Router;
use display::{get_display, SAMPLE_IMAGE_PATH};

/// Append one flushed line to `data/server.log` and to stderr.
pub fn log_line(message: impl AsRef<str>) {
    let now = chrono::Utc::now().with_timezone(&chrono_tz::America::New_York);
    let line = format!(
        "{} {}\n",
        now.format("%Y-%m-%d %H:%M:%S %Z"),
        message.as_ref()
    );
    eprint!("{line}");
    let _ = std::io::stderr().flush();
    let _ = std::fs::create_dir_all("data");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("data/server.log")
    {
        let _ = file.write_all(line.as_bytes());
        let _ = file.flush();
    }
}

pub fn app() -> Router {
    routes(feed::FeedInner::live())
}

/// Device routes plus the hourly Eastern Time job that refreshes the post cache.
pub fn app_with_refresh() -> Router {
    let feed = feed::FeedInner::live();
    feed.spawn_hourly_refresh();
    routes(feed)
}

fn routes(feed: feed::SharedFeed) -> Router {
    Router::new()
        .route("/api/setup", get(setup::get_setup))
        .route("/api/display", get(get_display))
        .route(SAMPLE_IMAGE_PATH, get(sample_image::get_sample_image))
        .route("/images/{file}", get(feed::get_feed_image))
        .with_state(feed)
}
