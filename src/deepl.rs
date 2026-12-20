//! Minimal DeepL API (v2) client, reusing its HTTPS connection.

use serde::Deserialize;
use std::time::Duration;

pub struct DeepL {
    http: reqwest::blocking::Client,
    key: String,
}

#[derive(Deserialize)]
struct TranslateResponse {
    translations: Vec<Translation>,
}

#[derive(Deserialize)]
struct Translation {
    detected_source_language: String,
    text: String,
}

#[derive(Deserialize)]
struct UsageResponse {
    character_count: u64,
    character_limit: u64,
}

pub struct Translated {
    pub text: String,
    /// Code returned by DeepL, e.g. "FR", "EN".
    pub detected: String,
}

impl DeepL {
    pub fn new() -> Self {
        let http = reqwest::blocking::Client::builder()
            .user_agent("glose/0.1")
            .timeout(Duration::from_secs(20))
            .pool_idle_timeout(Duration::from_secs(90))
            .tcp_keepalive(Duration::from_secs(30))
            .build()
            .expect("client HTTP");
        Self {
            http,
            key: String::new(),
        }
    }

    pub fn set_key(&mut self, key: String) {
        self.key = key.trim().to_string();
    }

    pub fn has_key(&self) -> bool {
        !self.key.is_empty()
    }

    fn base(&self) -> &'static str {
        if self.key.ends_with(":fx") {
            "https://api-free.deepl.com/v2"
        } else {
            "https://api.deepl.com/v2"
        }
    }

    fn auth(&self) -> String {
        format!("DeepL-Auth-Key {}", self.key)
    }

    /// Translates `text` to `target`. `source` is a base language code ("EN"),
    /// or None to let DeepL detect it.
    pub fn translate(
        &self,
        text: &str,
        source: Option<&str>,
        target: &str,
    ) -> Result<Translated, String> {
        let mut body = serde_json::json!({ "text": [text], "target_lang": target });
        if let Some(s) = source {
            body["source_lang"] = s.into();
        }
        let resp = self
            .http
            .post(format!("{}/translate", self.base()))
            .header("Authorization", self.auth())
            .json(&body)
            .send()
            .map_err(|e| format!("Network error: {e}"))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(explain_status(status.as_u16()));
        }
        let mut r: TranslateResponse = resp.json().map_err(|e| format!("Invalid response: {e}"))?;
        let t = r.translations.pop().ok_or("Empty response")?;
        Ok(Translated {
            text: t.text,
            detected: t.detected_source_language,
        })
    }

    /// Returns (used, limit). Also used to warm up the TLS connection.
    pub fn usage(&self) -> Result<(u64, u64), String> {
        let resp = self
            .http
            .get(format!("{}/usage", self.base()))
            .header("Authorization", self.auth())
            .send()
            .map_err(|e| format!("Network error: {e}"))?;
        if !resp.status().is_success() {
            return Err(explain_status(resp.status().as_u16()));
        }
        let u: UsageResponse = resp.json().map_err(|e| format!("Invalid response: {e}"))?;
        Ok((u.character_count, u.character_limit))
    }
}

fn explain_status(code: u16) -> String {
    match code {
        401 | 403 => "API key rejected (check it in the settings)".into(),
        429 => "Too many requests, try again in a moment".into(),
        456 => "Monthly character quota exceeded".into(),
        500..=599 => format!("DeepL is unavailable (error {code})"),
        _ => format!("DeepL error {code}"),
    }
}
