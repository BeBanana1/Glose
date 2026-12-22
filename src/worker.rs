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
/// `translate` sends the text to DeepL, from a source language (None to detect it) to a target.
fn translate_with_fallback(
    translate: impl Fn(Option<&str>, &str) -> Result<deepl::Translated, String>,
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
        let t = translate(None, target)?;
        // Text already in the target language: switch to the fallback language.
        if same(&t.detected, target) && !same(secondary, target) {
            let t2 = translate(None, secondary)?;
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
    let t = translate(Some(source), to)?;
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
                    translate_with_fallback(
                        |from, to| client.translate(&text, from, to),
                        &source,
                        &target,
                        &secondary,
                    )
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// (source, target) of a request.
    type Request = (Option<String>, String);

    /// Runs `translate_with_fallback` with a stand-in for DeepL that detects `detected`.
    /// Returns its result and the requests.
    fn run(
        detected: &str,
        source: &str,
        target: &str,
        secondary: &str,
    ) -> (Result<Outcome, String>, Vec<Request>) {
        let requests = RefCell::new(Vec::new());
        let result = translate_with_fallback(
            |from, to| {
                requests
                    .borrow_mut()
                    .push((from.map(str::to_string), to.to_string()));
                Ok(deepl::Translated {
                    text: format!("in {to}"),
                    detected: from.unwrap_or(detected).to_string(),
                })
            },
            source,
            target,
            secondary,
        );
        (result, requests.into_inner())
    }

    #[test]
    fn another_language_goes_to_the_target() {
        let (result, requests) = run("EN", "", "FR", "EN-US");
        let o = result.ok().unwrap();
        assert_eq!((o.text.as_str(), o.lang.as_str()), ("in FR", "FR"));
        assert_eq!(o.detected, "EN");
        assert!(!o.fallback);
        assert_eq!(requests, [(None, "FR".to_string())]);
    }

    #[test]
    fn text_in_the_target_language_goes_to_the_fallback() {
        let (result, requests) = run("FR", "", "FR", "EN-US");
        let o = result.ok().unwrap();
        assert_eq!((o.text.as_str(), o.lang.as_str()), ("in EN-US", "EN-US"));
        assert!(o.fallback);
        assert_eq!(requests.len(), 2);
    }

    #[test]
    fn variants_count_as_the_same_language() {
        let (result, _) = run("EN", "", "EN-GB", "FR");
        assert_eq!(result.ok().unwrap().lang, "FR");
        // The fallback is a variant of the target: there is nothing better to offer.
        let (result, requests) = run("EN", "", "EN-GB", "EN-US");
        assert_eq!(result.ok().unwrap().lang, "EN-GB");
        assert_eq!(requests.len(), 1);
    }

    #[test]
    fn a_chosen_source_needs_a_single_request() {
        let (result, requests) = run("", "FR", "FR", "EN-US");
        assert!(result.ok().unwrap().fallback);
        assert_eq!(requests, [(Some("FR".to_string()), "EN-US".to_string())]);
    }

    #[test]
    fn a_chosen_source_equal_to_both_targets_is_an_error() {
        let (result, requests) = run("", "EN", "EN-GB", "EN-US");
        assert!(result.is_err());
        assert!(requests.is_empty());
    }

    #[test]
    fn an_error_from_deepl_is_passed_on() {
        let result = translate_with_fallback(|_, _| Err("Offline".into()), "", "FR", "EN-US");
        assert_eq!(result.err().unwrap(), "Offline");
    }

    #[test]
    fn numbers_are_grouped_by_thousands() {
        assert_eq!(fmt_num(0), "0");
        assert_eq!(fmt_num(999), "999");
        assert_eq!(fmt_num(1000), "1,000");
        assert_eq!(fmt_num(1234567), "1,234,567");
    }
}
