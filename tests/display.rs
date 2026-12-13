use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;
use trmnl_server::app;

#[tokio::test]
async fn get_display_returns_device_payload() {
    let app = app();
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/display")
                .header("host", "trmnl.local:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);

    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(json["status"], 0);
    let image_url = json["image_url"].as_str().unwrap();
    assert!(image_url.starts_with("http://trmnl.local:3000/images/"));
    assert!(image_url.ends_with(".png"));
    let filename = json["filename"].as_str().unwrap();
    assert!(image_url.ends_with(&format!("{filename}.png")));
    let refresh_rate = json["refresh_rate"].as_u64().unwrap();
    assert!((60..=18 * 3600).contains(&refresh_rate));
    assert_eq!(json["reset_firmware"], false);
    assert_eq!(json["update_firmware"], false);
    assert!(json["firmware_url"].is_null());
    assert_eq!(json["special_function"], "none");
    assert!(json["action"].is_null());
    assert_eq!(json["image_url_timeout"], 0);
    assert_eq!(json["maximum_compatibility"], false);
    assert_eq!(json["temperature_profile"], "default");

    let path = image_url
        .strip_prefix("http://trmnl.local:3000")
        .unwrap();
    let image = app
        .oneshot(
            Request::builder()
                .uri(path)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(image.status(), StatusCode::OK);
    assert_eq!(image.headers().get("content-type").unwrap(), "image/png");
    let bytes = image.into_body().collect().await.unwrap().to_bytes();
    assert!(bytes.len() <= 90_000, "png is {} bytes", bytes.len());
    let decoded = image::load_from_memory(&bytes).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (800, 480));
}

#[tokio::test]
async fn sample_image_is_an_og_png() {
    let response = app()
        .oneshot(
            Request::builder()
                .uri("/images/screen-00000000-0000000000.png")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get("content-type").unwrap(),
        "image/png"
    );

    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(bytes.len() <= 90_000, "png is {} bytes", bytes.len());

    let image = image::load_from_memory(&bytes).unwrap();
    assert_eq!(image.width(), 800);
    assert_eq!(image.height(), 480);
}

#[tokio::test]
async fn setup_points_at_the_sample_image() {
    let response = app()
        .oneshot(
            Request::builder()
                .uri("/api/setup")
                .header("host", "trmnl.local:3000")
                .header("id", "AA:BB:CC:DD:EE:FF")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(json["status"], 200);
    assert_eq!(json["api_key"], "local-dev-key");
    assert_eq!(json["friendly_id"], "LOCAL1");
    assert_eq!(
        json["image_url"],
        "http://trmnl.local:3000/images/screen-00000000-0000000000.png"
    );
    assert_eq!(json["message"], "Local server, device LOCAL1");
}
