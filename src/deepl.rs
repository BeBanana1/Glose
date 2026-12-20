//! Client minimal pour l'API DeepL (v2), avec connexion réutilisée.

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
    /// Code renvoyé par DeepL, ex. "FR", "EN".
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

    pub fn translate(&self, text: &str, target: &str) -> Result<Translated, String> {
        let body = serde_json::json!({ "text": [text], "target_lang": target });
        let resp = self
            .http
            .post(format!("{}/translate", self.base()))
            .header("Authorization", self.auth())
            .json(&body)
            .send()
            .map_err(|e| format!("Réseau : {e}"))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(explain_status(status.as_u16()));
        }
        let mut r: TranslateResponse =
            resp.json().map_err(|e| format!("Réponse invalide : {e}"))?;
        let t = r.translations.pop().ok_or("Réponse vide")?;
        Ok(Translated {
            text: t.text,
            detected: t.detected_source_language,
        })
    }

    /// Renvoie (utilisés, limite). Sert aussi à « réveiller » la connexion TLS.
    pub fn usage(&self) -> Result<(u64, u64), String> {
        let resp = self
            .http
            .get(format!("{}/usage", self.base()))
            .header("Authorization", self.auth())
            .send()
            .map_err(|e| format!("Réseau : {e}"))?;
        if !resp.status().is_success() {
            return Err(explain_status(resp.status().as_u16()));
        }
        let u: UsageResponse = resp.json().map_err(|e| format!("Réponse invalide : {e}"))?;
        Ok((u.character_count, u.character_limit))
    }
}

fn explain_status(code: u16) -> String {
    match code {
        401 | 403 => "Clé API refusée (vérifie-la dans les paramètres)".into(),
        429 => "Trop de requêtes, réessaie dans un instant".into(),
        456 => "Quota de caractères épuisé pour ce mois".into(),
        500..=599 => format!("DeepL est indisponible (erreur {code})"),
        _ => format!("Erreur DeepL {code}"),
    }
}
