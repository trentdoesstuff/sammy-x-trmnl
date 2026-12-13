use trmnl_server::{app_with_refresh, log_line};

#[tokio::main]
async fn main() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log_line(format!("panic: {info}"));
        previous(info);
    }));
    log_line(format!("starting pid {}", std::process::id()));
    tokio::spawn(watch_stop_signals());
    let listener = tokio::net::TcpListener::bind("0.0.0.0:3000")
        .await
        .expect("bind 0.0.0.0:3000");
    log_line("listening on 0.0.0.0:3000");
    axum::serve(listener, app_with_refresh())
        .await
        .expect("serve");
}

async fn watch_stop_signals() {
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = match signal(SignalKind::terminate()) {
        Ok(signal) => signal,
        Err(error) => {
            log_line(format!("could not watch SIGTERM: {error}"));
            return;
        }
    };
    let mut hangup = match signal(SignalKind::hangup()) {
        Ok(signal) => signal,
        Err(error) => {
            log_line(format!("could not watch SIGHUP: {error}"));
            return;
        }
    };
    let name = tokio::select! {
        result = tokio::signal::ctrl_c() => {
            if let Err(error) = result {
                log_line(format!("could not watch SIGINT: {error}"));
                return;
            }
            "SIGINT"
        }
        _ = term.recv() => "SIGTERM",
        _ = hangup.recv() => "SIGHUP",
    };
    log_line(format!("stopping after {name}"));
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    use trmnl_server::app;

    #[tokio::test]
    async fn display_returns_device_payload() {
        let response = app()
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
        assert_eq!(
            json["filename"].as_str().unwrap(),
            image_url
                .rsplit('/')
                .next()
                .unwrap()
                .trim_end_matches(".png")
        );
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
    }
}
