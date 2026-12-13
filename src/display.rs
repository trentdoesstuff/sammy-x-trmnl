use crate::feed::SharedFeed;
use axum::extract::State;
use axum::http::header::HOST;
use axum::http::HeaderMap;
use axum::Json;
use serde::Serialize;

/// Cache key the device stores on flash. Keep it stable until the image changes,
/// at or under 31 characters, and end it with a 10-digit timestamp.
pub const SCREEN_FILENAME: &str = "screen-00000000-0000000000";
pub const SAMPLE_IMAGE_PATH: &str = "/images/screen-00000000-0000000000.png";

pub fn request_host(headers: &HeaderMap) -> &str {
    headers
        .get(HOST)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("localhost:3000")
}

pub fn sample_image_url(host: &str) -> String {
    debug_assert!(SAMPLE_IMAGE_PATH.ends_with(&format!("{SCREEN_FILENAME}.png")));
    format!("http://{host}{SAMPLE_IMAGE_PATH}")
}

#[derive(Serialize)]
pub struct DisplayResponse {
    pub status: u64,
    pub image_url: String,
    pub filename: String,
    pub refresh_rate: u64,
    pub reset_firmware: bool,
    pub update_firmware: bool,
    pub firmware_url: Option<String>,
    pub special_function: String,
    pub action: Option<String>,
    pub image_url_timeout: u32,
    pub maximum_compatibility: bool,
    pub temperature_profile: String,
}

pub async fn get_display(
    State(feed): State<SharedFeed>,
    headers: HeaderMap,
) -> Json<DisplayResponse> {
    let host = request_host(&headers);
    let width = header_u32(&headers, "width", 800, 2_000);
    let height = header_u32(&headers, "height", 480, 1_600);
    let (filename, image_path) = feed.screen(width, height).await;
    let refresh_rate = feed.refresh_rate().await;
    crate::log_line(format!(
        "Served display {filename}, next device wake in {refresh_rate}s"
    ));

    Json(DisplayResponse {
        status: 0,
        image_url: format!("http://{host}{image_path}"),
        filename,
        refresh_rate,
        reset_firmware: false,
        update_firmware: false,
        firmware_url: None,
        special_function: "none".to_string(),
        action: None,
        image_url_timeout: 0,
        maximum_compatibility: false,
        temperature_profile: "default".to_string(),
    })
}

fn header_u32(headers: &HeaderMap, name: &str, default: u32, max: u32) -> u32 {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse().ok())
        .filter(|value| (100..=max).contains(value))
        .unwrap_or(default)
}
