//! Languages offered by Glose, and their positions in the combo boxes.

use slint::{ModelRc, SharedString, VecModel};

/// (DeepL code, display name)
pub const LANGS: &[(&str, &str)] = &[
    ("FR", "French"),
    ("EN-US", "English (US)"),
    ("EN-GB", "English (UK)"),
    ("DE", "German"),
    ("ES", "Spanish"),
    ("IT", "Italian"),
    ("PT-BR", "Portuguese (BR)"),
    ("PT-PT", "Portuguese (PT)"),
    ("NL", "Dutch"),
    ("PL", "Polish"),
    ("RU", "Russian"),
    ("UK", "Ukrainian"),
    ("JA", "Japanese"),
    ("ZH-HANS", "Chinese (simplified)"),
    ("KO", "Korean"),
    ("AR", "Arabic"),
    ("SV", "Swedish"),
    ("DA", "Danish"),
    ("FI", "Finnish"),
    ("NB", "Norwegian"),
    ("CS", "Czech"),
    ("TR", "Turkish"),
    ("EL", "Greek"),
    ("HU", "Hungarian"),
    ("RO", "Romanian"),
    ("ID", "Indonesian"),
];

pub fn lang_base(code: &str) -> &str {
    code.split('-').next().unwrap_or(code)
}

pub fn lang_index(code: &str) -> usize {
    LANGS.iter().position(|(c, _)| *c == code).unwrap_or(0)
}

/// DeepL code of the target language at a combo box index.
pub fn target_code(index: i32) -> &'static str {
    usize::try_from(index)
        .ok()
        .and_then(|i| LANGS.get(i))
        .map_or(LANGS[0].0, |(c, _)| c)
}

/// Target index for a base language code, preferring `preferred` when it is
/// a variant of that language ("EN" + "EN-GB" -> EN-GB, otherwise the first one).
pub fn target_index_for(base: &str, preferred: &str) -> Option<usize> {
    if lang_base(preferred).eq_ignore_ascii_case(base) {
        return Some(lang_index(preferred));
    }
    LANGS
        .iter()
        .position(|(c, _)| lang_base(c).eq_ignore_ascii_case(base))
}

/// Source languages accepted by DeepL: the base codes of `LANGS`, without duplicates.
pub fn source_codes() -> Vec<&'static str> {
    let mut codes: Vec<&'static str> = Vec::new();
    for (c, _) in LANGS {
        let base = lang_base(c);
        if !codes.contains(&base) {
            codes.push(base);
        }
    }
    codes
}

/// Source combo box index of a code; 0 is "Detect language" (empty code).
pub fn source_index(code: &str) -> usize {
    source_codes()
        .iter()
        .position(|c| c.eq_ignore_ascii_case(code))
        .map_or(0, |i| i + 1)
}

/// Source code at a combo box index; empty for "Detect language".
pub fn source_code(index: i32) -> String {
    usize::try_from(index)
        .ok()
        .and_then(|i| i.checked_sub(1))
        .and_then(|i| source_codes().get(i).copied())
        .unwrap_or("")
        .to_string()
}

/// Source language names for a combo box, with `first` as the "detect" row.
pub fn source_model(first: &str) -> ModelRc<SharedString> {
    let mut names = vec![SharedString::from(first)];
    names.extend(source_codes().iter().map(|c| detected_name(c).into()));
    ModelRc::new(VecModel::from(names))
}

/// Short name of a detected source language ("EN" -> "English").
pub fn detected_name(code: &str) -> String {
    let base = lang_base(code).to_uppercase();
    LANGS
        .iter()
        .find(|(c, _)| lang_base(c) == base)
        .map(|(_, n)| n.split(" (").next().unwrap_or(n).to_string())
        .unwrap_or(base)
}
