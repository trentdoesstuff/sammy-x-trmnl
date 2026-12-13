use crate::display::{request_host, sample_image_url};
use axum::http::HeaderMap;
use axum::Json;
use serde::Serialize;

pub const API_KEY: &str = "local-dev-key";
pub const FRIENDLY_ID: &str = "LOCAL1";

#[derive(Serialize)]
pub struct SetupResponse {
    pub status: u16,
    pub api_key: String,
    pub friendly_id: String,
    pub image_url: String,
    pub message: String,
}

pub async fn get_setup(headers: HeaderMap) -> Json<SetupResponse> {
    let host = request_host(&headers);
    Json(SetupResponse {
        status: 200,
        api_key: API_KEY.to_string(),
        friendly_id: FRIENDLY_ID.to_string(),
        image_url: sample_image_url(host),
        message: format!("Local server, device {FRIENDLY_ID}"),
    })
}
