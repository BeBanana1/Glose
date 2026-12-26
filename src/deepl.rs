//! Minimal DeepL API (v2) client, reusing its HTTPS connection.

use crate::win::http::{Client, Error};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::cell::OnceCell;

const USER_AGENT: &str = concat!("glose/", env!("CARGO_PKG_VERSION"));

pub struct DeepL {
    /// Created by the first request. If that fails, the request returns the error, and the
    /// next one tries again.
    http: OnceCell<Client>,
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
        Self {
            http: OnceCell::new(),
            key: String::new(),
        }
    }

    fn http(&self) -> Result<&Client, Error> {
        if let Some(client) = self.http.get() {
            return Ok(client);
        }
        let client = Client::new(USER_AGENT)?;
        Ok(self.http.get_or_init(|| client))
    }

    pub fn set_key(&mut self, key: String) {
        self.key = key.trim().to_string();
    }

    pub fn has_key(&self) -> bool {
        !self.key.is_empty()
    }

    fn host(&self) -> &'static str {
        if self.key.ends_with(":fx") {
            "api-free.deepl.com"
        } else {
            "api.deepl.com"
        }
    }

    /// Sends a request to the API, with a JSON body unless it is empty, and reads its JSON
    /// answer.
    fn request<T: DeserializeOwned>(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
    ) -> Result<T, String> {
        let auth = format!("DeepL-Auth-Key {}", self.key);
        let mut headers = vec![("Authorization", auth.as_str())];
        if !body.is_empty() {
            headers.push(("Content-Type", "application/json"));
        }
        let response = self
            .http()
            .and_then(|http| http.request(method, self.host(), path, &headers, body))
            .map_err(|e| match e {
                // The key is the only header that can hold one.
                Error::InvalidHeader => "The API key contains an invalid character".to_string(),
                e => e.to_string(),
            })?;
        if !(200..300).contains(&response.status) {
            return Err(explain_status(response.status));
        }
        serde_json::from_slice(&response.body).map_err(|e| format!("Invalid response: {e}"))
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
        let mut r: TranslateResponse =
            self.request("POST", "/v2/translate", body.to_string().as_bytes())?;
        let t = r.translations.pop().ok_or("Empty response")?;
        Ok(Translated {
            text: t.text,
            detected: t.detected_source_language,
        })
    }

    /// Returns the characters (used, allowed) this month.
    pub fn usage(&self) -> Result<(u64, u64), String> {
        let u: UsageResponse = self.request("GET", "/v2/usage", &[])?;
        Ok((u.character_count, u.character_limit))
    }
}

fn explain_status(code: u16) -> String {
    match code {
        401 | 403 => "API key rejected (check it in the settings)".into(),
        407 => "The proxy asks for a password, which Glose does not support".into(),
        413 => "The text is too long for DeepL".into(),
        429 => "Too many requests, try again in a moment".into(),
        456 => "Monthly character quota exceeded".into(),
        500..=599 => format!("DeepL is unavailable (error {code})"),
        _ => format!("DeepL error {code}"),
    }
}
