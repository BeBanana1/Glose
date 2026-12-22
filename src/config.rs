//! Settings kept in `%APPDATA%\Glose\config.json`.

use crate::hotkey::DEFAULT_HOTKEY;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Missing fields take their default value, so a partial file still loads.
#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    /// Default source language (base code); empty to detect it.
    pub source: String,
    /// Default target language.
    pub target: String,
    /// Fallback target when the detected language is already the target.
    pub secondary: String,
    pub hotkey: String,
    /// One of `THEMES`: "system" follows the Windows setting.
    pub theme: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            source: String::new(),
            target: "FR".into(),
            secondary: "EN-US".into(),
            hotkey: DEFAULT_HOTKEY.into(),
            theme: THEMES[0].into(),
        }
    }
}

/// Theme choices, in the order of the settings list. Unknown values mean "system".
pub const THEMES: [&str; 3] = ["system", "light", "dark"];

pub fn theme_index(theme: &str) -> usize {
    THEMES.iter().position(|t| *t == theme).unwrap_or(0)
}

pub fn config_path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("Glose").join("config.json"))
}

pub fn load_config() -> Config {
    config_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        // Some editors save UTF-8 with a byte order mark, which JSON does not allow.
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

pub fn save_config(c: &Config) {
    if let Some(p) = config_path() {
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(p, serde_json::to_string_pretty(c).unwrap());
    }
}
