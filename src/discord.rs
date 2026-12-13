use reqwest::Client;

const WEBHOOK_KEY: &str = "testing_server_general_webhook";

pub fn webhook_url() -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    let raw = std::fs::read_to_string(format!("{home}/.config/discord/webhooks")).ok()?;
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() == WEBHOOK_KEY && allowed_webhook(value.trim()) {
            return Some(value.trim().to_string());
        }
    }
    None
}

pub async fn post_screen(client: &Client, url: &str, content: &str, png: Vec<u8>) -> Result<(), String> {
    let file = reqwest::multipart::Part::bytes(png)
        .file_name("screen.png")
        .mime_str("image/png")
        .map_err(|_| "Could not attach the screen image".to_string())?;
    let form = reqwest::multipart::Form::new()
        .text(
            "payload_json",
            serde_json::json!({ "content": content }).to_string(),
        )
        .part("files[0]", file);
    let response = client
        .post(url)
        .multipart(form)
        .send()
        .await
        .map_err(|_| "Discord request failed".to_string())?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err(format!("Discord responded {}", response.status()))
    }
}

fn allowed_webhook(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    parsed.scheme() == "https"
        && matches!(
            parsed.host_str(),
            Some("discord.com") | Some("discordapp.com")
        )
        && parsed.path().starts_with("/api/webhooks/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_discord_webhook_urls() {
        assert!(allowed_webhook(
            "https://discord.com/api/webhooks/123/abc"
        ));
        assert!(allowed_webhook(
            "https://discordapp.com/api/webhooks/123/abc"
        ));
        assert!(!allowed_webhook("http://discord.com/api/webhooks/123/abc"));
        assert!(!allowed_webhook("https://example.com/api/webhooks/123/abc"));
        assert!(!allowed_webhook("https://discord.com/api/v10/channels/1"));
    }
}
