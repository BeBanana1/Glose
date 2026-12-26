//! Settings kept in `%APPDATA%\Glose\config.json`.

use crate::hotkey::DEFAULT_HOTKEY;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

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
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| parse_config(&s))
        .unwrap_or_default()
}

fn parse_config(json: &str) -> Option<Config> {
    // Some editors save UTF-8 with a byte order mark, which JSON does not allow.
    serde_json::from_str(json.trim_start_matches('\u{feff}')).ok()
}

/// Returns true if the config file was written.
pub fn save_config(c: &Config) -> bool {
    let Some(path) = config_path() else {
        return false;
    };
    serde_json::to_string_pretty(c).is_ok_and(|json| write_atomic(&path, json.as_bytes()).is_ok())
}

/// Replaces a file in one step, so that a crash or a full disk cannot leave half of it:
/// the config would then be lost.
fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let temporary = path.with_extension("tmp");
    let result = File::create(&temporary)
        .and_then(|mut file| {
            file.write_all(data)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fields_take_their_default() {
        let c = parse_config(r#"{ "target": "DE" }"#).unwrap();
        assert_eq!(c.target, "DE");
        assert_eq!(c.source, "");
        assert_eq!(c.secondary, "EN-US");
        assert_eq!(c.hotkey, DEFAULT_HOTKEY);
        assert_eq!(c.theme, "system");
    }

    #[test]
    fn unknown_fields_and_a_byte_order_mark_are_accepted() {
        let c = parse_config("\u{feff}{ \"theme\": \"dark\", \"from_the_future\": 1 }").unwrap();
        assert_eq!(theme_index(&c.theme), 2);
    }

    #[test]
    fn invalid_json_is_refused() {
        assert!(parse_config("{ target: DE").is_none());
    }

    #[test]
    fn a_saved_config_loads_unchanged() {
        let saved = Config {
            source: "EN".into(),
            target: "PT-BR".into(),
            secondary: "FR".into(),
            hotkey: "Win+F2".into(),
            theme: "light".into(),
        };
        let json = serde_json::to_string_pretty(&saved).unwrap();
        let loaded = parse_config(&json).unwrap();
        assert_eq!(serde_json::to_string_pretty(&loaded).unwrap(), json);
    }

    #[test]
    fn a_file_is_replaced_in_one_step() {
        let folder = std::env::temp_dir().join(format!("glose-test-{}", std::process::id()));
        let path = folder.join("new").join("config.json");
        write_atomic(&path, b"a first, longer text").unwrap();
        write_atomic(&path, b"second").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"second");
        let files = fs::read_dir(path.parent().unwrap()).unwrap().count();
        assert_eq!(files, 1, "the temporary file is still there");

        // A folder cannot be replaced: the error comes back, and nothing is left behind.
        let taken = folder.join("taken");
        fs::create_dir_all(taken.join("content")).unwrap();
        assert!(write_atomic(&taken, b"text").is_err());
        assert!(!folder.join("taken.tmp").exists());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn an_unknown_theme_follows_windows() {
        assert_eq!(theme_index("sepia"), 0);
    }
}
