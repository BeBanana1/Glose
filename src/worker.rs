//! Network thread: runs the DeepL requests one at a time, away from the UI thread.

use crate::app::with_state;
use crate::languages::lang_base;
use crate::{AppWindow, deepl};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Receiver;

pub enum Job {
    SetKey(String),
    Usage,
    Translate {
        seq: u64,
        text: String,
        /// Base code, or empty to detect it.
        source: String,
        target: String,
        secondary: String,
    },
}

pub struct Outcome {
    pub text: String,
    /// Source language code returned by DeepL, e.g. "FR".
    pub detected: String,
    /// Language of `text`: the target, or the fallback language.
    pub lang: String,
    pub fallback: bool,
}

/// Translates to `target`, or to `secondary` when the text is already in the target language.
/// Variants of one language (EN-US, EN-GB) count as the same language.
fn translate_with_fallback(
    client: &deepl::DeepL,
    text: &str,
    source: &str,
    target: &str,
    secondary: &str,
) -> Result<Outcome, String> {
    let same = |a: &str, b: &str| lang_base(a).eq_ignore_ascii_case(lang_base(b));
    let outcome = |t: deepl::Translated, lang: &str| Outcome {
        text: t.text,
        detected: t.detected,
        lang: lang.to_string(),
        fallback: lang != target,
    };

    if source.is_empty() {
        let t = client.translate(text, None, target)?;
        // Text already in the target language: switch to the fallback language.
        if same(&t.detected, target) && !same(secondary, target) {
            let t2 = client.translate(text, None, secondary)?;
            return Ok(outcome(t2, secondary));
        }
        return Ok(outcome(t, target));
    }

    // Chosen source: pick the fallback before asking DeepL.
    let to = if same(source, target) {
        secondary
    } else {
        target
    };
    if same(source, to) {
        return Err("The source and target languages are the same".into());
    }
    let t = client.translate(text, Some(source), to)?;
    Ok(outcome(t, to))
}

pub fn worker(rx: Receiver<Job>, ui: slint::Weak<AppWindow>, latest: Arc<AtomicU64>) {
    let mut client = deepl::DeepL::new();

    let post_usage = |r: Result<(u64, u64), String>, ui: &slint::Weak<AppWindow>| {
        let (text, is_error) = match r {
            Ok((used, limit)) => (
                format!(
                    "This month: {} / {} characters",
                    fmt_num(used),
                    fmt_num(limit)
                ),
                false,
            ),
            Err(e) => (e, true),
        };
        let _ = ui.upgrade_in_event_loop(move |app| {
            with_state(|st| {
                // The key may have been removed in the meantime.
                if st.has_key.get() {
                    app.set_usage_text(text.into());
                    app.set_usage_is_error(is_error);
                }
            });
        });
    };

    while let Ok(job) = rx.recv() {
        match job {
            Job::SetKey(k) => client.set_key(k),
            Job::Usage => {
                if client.has_key() {
                    post_usage(client.usage(), &ui);
                }
            }
            Job::Translate {
                seq,
                text,
                source,
                target,
                secondary,
            } => {
                if seq != latest.load(Ordering::SeqCst) {
                    continue; // superseded by a more recent keystroke
                }
                let result = if !client.has_key() {
                    Err("Add your DeepL API key in the settings".to_string())
                } else {
                    translate_with_fallback(&client, &text, &source, &target, &secondary)
                };
                let _ = ui.upgrade_in_event_loop(move |_| {
                    with_state(|st| st.show_result(seq, result));
                });
            }
        }
    }
}

pub fn fmt_num(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}
