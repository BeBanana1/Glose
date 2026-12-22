#![windows_subsystem = "windows"]

mod deepl;
mod win;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, ModelRc, PhysicalPosition, SharedString, Timer, TimerMode, VecModel};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

slint::include_modules!();

const DEFAULT_HOTKEY: &str = "Ctrl+Alt+D";

/// Longest text translated without asking first. A whole document selected by mistake
/// could use up the monthly quota.
const MAX_AUTO_CHARS: usize = 5000;

fn default_hotkey() -> String {
    DEFAULT_HOTKEY.to_string()
}

/// Hotkey label: the held modifiers followed by `key` ("Ctrl+Alt+D").
fn hotkey_label(m: &win::Modifiers, key: &str) -> String {
    let mut parts = Vec::new();
    for (held, name) in [
        (m.ctrl, "Ctrl"),
        (m.alt, "Alt"),
        (m.shift, "Shift"),
        (m.win, "Win"),
    ] {
        if held {
            parts.push(name);
        }
    }
    parts.push(key);
    parts.join("+")
}

/// "Ctrl+Alt+D" -> HotKey.
/// Also accepts the French labels ("Maj", "Espace") written by older versions.
fn parse_hotkey(s: &str) -> Option<HotKey> {
    let mut mods = Modifiers::empty();
    let mut code = None;
    for part in s.split('+').map(str::trim) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" => mods |= Modifiers::CONTROL,
            "alt" => mods |= Modifiers::ALT,
            "maj" | "shift" => mods |= Modifiers::SHIFT,
            "win" => mods |= Modifiers::META,
            "espace" | "space" => code = Some(Code::Space),
            k => {
                let c = k.to_ascii_uppercase();
                code = Some(match c.as_str() {
                    "A" => Code::KeyA,
                    "B" => Code::KeyB,
                    "C" => Code::KeyC,
                    "D" => Code::KeyD,
                    "E" => Code::KeyE,
                    "F" => Code::KeyF,
                    "G" => Code::KeyG,
                    "H" => Code::KeyH,
                    "I" => Code::KeyI,
                    "J" => Code::KeyJ,
                    "K" => Code::KeyK,
                    "L" => Code::KeyL,
                    "M" => Code::KeyM,
                    "N" => Code::KeyN,
                    "O" => Code::KeyO,
                    "P" => Code::KeyP,
                    "Q" => Code::KeyQ,
                    "R" => Code::KeyR,
                    "S" => Code::KeyS,
                    "T" => Code::KeyT,
                    "U" => Code::KeyU,
                    "V" => Code::KeyV,
                    "W" => Code::KeyW,
                    "X" => Code::KeyX,
                    "Y" => Code::KeyY,
                    "Z" => Code::KeyZ,
                    "0" => Code::Digit0,
                    "1" => Code::Digit1,
                    "2" => Code::Digit2,
                    "3" => Code::Digit3,
                    "4" => Code::Digit4,
                    "5" => Code::Digit5,
                    "6" => Code::Digit6,
                    "7" => Code::Digit7,
                    "8" => Code::Digit8,
                    "9" => Code::Digit9,
                    "F1" => Code::F1,
                    "F2" => Code::F2,
                    "F3" => Code::F3,
                    "F4" => Code::F4,
                    "F5" => Code::F5,
                    "F6" => Code::F6,
                    "F7" => Code::F7,
                    "F8" => Code::F8,
                    "F9" => Code::F9,
                    "F10" => Code::F10,
                    "F11" => Code::F11,
                    "F12" => Code::F12,
                    _ => return None,
                })
            }
        }
    }
    let code = code?;
    let is_fkey = matches!(
        code,
        Code::F1
            | Code::F2
            | Code::F3
            | Code::F4
            | Code::F5
            | Code::F6
            | Code::F7
            | Code::F8
            | Code::F9
            | Code::F10
            | Code::F11
            | Code::F12
    );
    // A letter alone or with Shift only would type text: require Ctrl, Alt or Win.
    if !is_fkey && (mods - Modifiers::SHIFT).is_empty() {
        return None;
    }
    Some(HotKey::new(
        if mods.is_empty() { None } else { Some(mods) },
        code,
    ))
}

/// (DeepL code, display name)
const LANGS: &[(&str, &str)] = &[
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

fn lang_base(code: &str) -> &str {
    code.split('-').next().unwrap_or(code)
}

fn lang_index(code: &str) -> usize {
    LANGS.iter().position(|(c, _)| *c == code).unwrap_or(0)
}

/// DeepL code of the target language at a combo box index.
fn target_code(index: i32) -> &'static str {
    usize::try_from(index)
        .ok()
        .and_then(|i| LANGS.get(i))
        .map_or(LANGS[0].0, |(c, _)| c)
}

/// Target index for a base language code, preferring `preferred` when it is
/// a variant of that language ("EN" + "EN-GB" -> EN-GB, otherwise the first one).
fn target_index_for(base: &str, preferred: &str) -> Option<usize> {
    if lang_base(preferred).eq_ignore_ascii_case(base) {
        return Some(lang_index(preferred));
    }
    LANGS
        .iter()
        .position(|(c, _)| lang_base(c).eq_ignore_ascii_case(base))
}

/// Source languages accepted by DeepL: the base codes of `LANGS`, without duplicates.
fn source_codes() -> Vec<&'static str> {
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
fn source_index(code: &str) -> usize {
    source_codes()
        .iter()
        .position(|c| c.eq_ignore_ascii_case(code))
        .map_or(0, |i| i + 1)
}

/// Source code at a combo box index; empty for "Detect language".
fn source_code(index: i32) -> String {
    usize::try_from(index)
        .ok()
        .and_then(|i| i.checked_sub(1))
        .and_then(|i| source_codes().get(i).copied())
        .unwrap_or("")
        .to_string()
}

/// Source language names for a combo box, with `first` as the "detect" row.
fn source_model(first: &str) -> ModelRc<SharedString> {
    let mut names = vec![SharedString::from(first)];
    names.extend(source_codes().iter().map(|c| detected_name(c).into()));
    ModelRc::new(VecModel::from(names))
}

/// Short name of a detected source language ("EN" -> "English").
fn detected_name(code: &str) -> String {
    let base = lang_base(code).to_uppercase();
    LANGS
        .iter()
        .find(|(c, _)| lang_base(c) == base)
        .map(|(_, n)| n.split(" (").next().unwrap_or(n).to_string())
        .unwrap_or(base)
}

// ---------------------------------------------------------------- config

/// Missing fields take their default value, so a partial file still loads.
#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Config {
    /// Default source language (base code); empty to detect it.
    source: String,
    /// Default target language.
    target: String,
    /// Fallback target when the detected language is already the target.
    secondary: String,
    hotkey: String,
    /// One of `THEMES`: "system" follows the Windows setting.
    theme: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            source: String::new(),
            target: "FR".into(),
            secondary: "EN-US".into(),
            hotkey: default_hotkey(),
            theme: THEMES[0].into(),
        }
    }
}

/// Theme choices, in the order of the settings list. Unknown values mean "system".
const THEMES: [&str; 3] = ["system", "light", "dark"];

fn theme_index(theme: &str) -> usize {
    THEMES.iter().position(|t| *t == theme).unwrap_or(0)
}

fn config_path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("Glose").join("config.json"))
}

fn load_config() -> Config {
    config_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        // Some editors save UTF-8 with a byte order mark, which JSON does not allow.
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

fn save_config(c: &Config) {
    if let Some(p) = config_path() {
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(p, serde_json::to_string_pretty(c).unwrap());
    }
}

// ---------------------------------------------------------------- network worker

enum Job {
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

struct Outcome {
    text: String,
    /// Source language code returned by DeepL, e.g. "FR".
    detected: String,
    /// Language of `text`: the target, or the fallback language.
    lang: String,
    fallback: bool,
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

fn worker(rx: Receiver<Job>, ui: slint::Weak<AppWindow>, latest: Arc<AtomicU64>) {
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

fn fmt_num(n: u64) -> String {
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

// ---------------------------------------------------------------- UI state

struct State {
    app: AppWindow,
    jobs: Sender<Job>,
    latest: Arc<AtomicU64>,
    config: RefCell<Config>,
    has_key: Cell<bool>,
    debounce: Timer,
    watch: Timer,
    copied: Timer,
    seen_focus: Cell<bool>,
    shown_at: Cell<Instant>,
    hotkeys: GlobalHotKeyManager,
    current_hotkey: Cell<Option<HotKey>>,
    open_item: MenuItem,
    /// First row of the popup's source list ("Detect language" or "French (detected)").
    detect_row: RefCell<String>,
    /// (source language, result language) of the translation on screen.
    last: RefCell<Option<(String, String)>>,
    /// Set while a slow application may still deliver the selection: `latest` and the source
    /// text when the popup opened. If they changed since, the user moved on.
    awaiting: RefCell<Option<(u64, SharedString)>>,
}

thread_local! {
    static STATE: RefCell<Option<Rc<State>>> = const { RefCell::new(None) };
}

fn with_state(f: impl FnOnce(&Rc<State>)) {
    STATE.with(|s| {
        if let Some(st) = s.borrow().as_ref() {
            f(st)
        }
    });
}

fn hwnd(app: &AppWindow) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = app.window().window_handle();
    let wh = handle.window_handle().ok()?;
    match wh.as_raw() {
        RawWindowHandle::Win32(w) => Some(w.hwnd.get()),
        _ => None,
    }
}

impl State {
    /// Keeps the source text on screen without sending it to DeepL, until the user asks for
    /// it with the Translate button. `status` tells why.
    fn hold(&self, status: &str) {
        self.debounce.stop();
        // Also drops any translation still in flight.
        self.latest.fetch_add(1, Ordering::SeqCst);
        if self.app.get_result_text().is_empty() {
            self.set_detected(None);
        }
        self.app.set_busy(false);
        self.app.set_status_is_error(false);
        self.app.set_status(status.into());
        self.app.set_unsent(true);
    }

    /// Translates the source text, unless it is waiting for the user (see `hold`).
    fn translate_unless_held(&self) {
        if !self.app.get_unsent() {
            self.translate_now();
        }
    }

    /// Same, for a translation the user did not explicitly ask for: a new selection, a pause
    /// in the typing... A very long text then waits for the user.
    fn translate_auto(&self) {
        let count = self.app.get_source_text().chars().count();
        if count > MAX_AUTO_CHARS && !self.app.get_unsent() {
            self.hold(&format!(
                "{} characters, not sent yet",
                fmt_num(count as u64)
            ));
        } else {
            self.translate_unless_held();
        }
    }

    fn translate_now(&self) {
        self.debounce.stop();
        self.app.set_unsent(false);
        let text = self.app.get_source_text().to_string();
        let source = source_code(self.app.get_source_index());
        if !source.is_empty() {
            self.set_detected(None);
        }
        if text.trim().is_empty() {
            // Also drops any translation still in flight.
            self.latest.fetch_add(1, Ordering::SeqCst);
            self.last.borrow_mut().take();
            self.set_detected(None);
            self.app.set_result_text("".into());
            self.app.set_status("".into());
            self.app.set_busy(false);
            return;
        }
        let seq = self.latest.fetch_add(1, Ordering::SeqCst) + 1;
        let target = target_code(self.app.get_target_index());
        // The default target and the fallback language take turns: once the popup has
        // switched to the fallback, text in that language goes back to the default target.
        let secondary = {
            let cfg = self.config.borrow();
            if lang_base(target).eq_ignore_ascii_case(lang_base(&cfg.secondary)) {
                cfg.target.clone()
            } else {
                cfg.secondary.clone()
            }
        };
        self.app.set_busy(true);
        let _ = self.jobs.send(Job::Translate {
            seq,
            text,
            source,
            target: target.to_string(),
            secondary,
        });
    }

    fn show_result(&self, seq: u64, result: Result<Outcome, String>) {
        if seq != self.latest.load(Ordering::SeqCst) {
            return;
        }
        let app = &self.app;
        app.set_busy(false);
        match result {
            Ok(o) => {
                if app.get_source_index() == 0 {
                    self.set_detected(Some(&o.detected));
                }
                let status = if o.fallback {
                    // Show the language actually used in the target selector.
                    app.set_target_index(lang_index(&o.lang) as i32);
                    format!(
                        "Already in {} → switched to {}",
                        detected_name(&o.detected),
                        LANGS[lang_index(&o.lang)].1
                    )
                } else {
                    format!("{} characters", app.get_source_text().chars().count())
                };
                app.set_result_text(o.text.into());
                app.set_status_is_error(false);
                app.set_status(status.into());
                *self.last.borrow_mut() = Some((o.detected, o.lang));
            }
            Err(e) => {
                app.set_status_is_error(true);
                app.set_status(e.into());
            }
        }
    }

    /// Shows the detected language in the first row of the popup's source list.
    fn set_detected(&self, code: Option<&str>) {
        let label = match code {
            Some(c) => format!("{} (detected)", detected_name(c)),
            None => "Detect language".to_string(),
        };
        if *self.detect_row.borrow() != label {
            // ComboBox only refreshes its text when the whole model changes.
            self.app.set_popup_source_languages(source_model(&label));
            *self.detect_row.borrow_mut() = label;
        }
    }

    /// Selects the default languages in the popup. Returns true if they changed.
    fn reset_languages(&self) -> bool {
        let cfg = self.config.borrow();
        let source = source_index(&cfg.source) as i32;
        let target = lang_index(&cfg.target) as i32;
        let changed =
            self.app.get_source_index() != source || self.app.get_target_index() != target;
        self.app.set_source_index(source);
        self.app.set_target_index(target);
        changed
    }

    /// Shows the saved settings in the settings view, dropping unsaved edits.
    fn sync_settings(&self) {
        self.app
            .set_api_key(win::cred_read().unwrap_or_default().into());
        self.app.set_autostart(win::autostart_enabled());
        let cfg = self.config.borrow();
        self.app
            .set_default_source_index(source_index(&cfg.source) as i32);
        self.app
            .set_default_target_index(lang_index(&cfg.target) as i32);
        self.app
            .set_secondary_index(lang_index(&cfg.secondary) as i32);
        self.app.set_theme_index(theme_index(&cfg.theme) as i32);
    }

    /// Asks DeepL for the characters used this month, shown in the settings view.
    fn refresh_usage(&self) {
        let _ = self.jobs.send(Job::Usage);
    }

    /// Applies the theme from the config to the UI colors and to the backdrop tint.
    /// "system" is read from the Windows setting each time, so that both always agree,
    /// even after Windows switched themes while Glose was running.
    fn apply_theme(&self) {
        let dark = match THEMES[theme_index(&self.config.borrow().theme)] {
            "light" => false,
            "dark" => true,
            _ => win::system_dark_mode(),
        };
        self.app.invoke_set_dark_theme(dark);
        if let Some(h) = hwnd(&self.app) {
            win::set_dark_backdrop(h, dark);
        }
    }

    /// Shows the popup next to `cursor`, on the settings if `settings` is true or there is
    /// no API key yet, otherwise on the translation view, whichever view was open before.
    /// A captured selection is translated right away. Clipboard text is only shown: it is
    /// sent to DeepL when the user asks for it.
    fn show_popup(
        self: &Rc<Self>,
        captured: Option<win::Captured>,
        cursor: (i32, i32),
        settings: bool,
    ) {
        let app = &self.app;
        self.awaiting.take();
        let settings = settings || !self.has_key.get();
        if settings && app.get_settings_open() && !app.window().is_visible() {
            // Hidden on the settings and shown on them again: `settings-opened` is not called.
            self.refresh_usage();
        }
        app.set_settings_open(settings);
        // Each new opening starts from the default languages.
        let mut retranslate = !app.window().is_visible() && self.reset_languages();
        let (text, from_clipboard) = match &captured {
            Some(win::Captured::Selection(t)) => (t.trim(), false),
            Some(win::Captured::Clipboard(t)) => (t.trim(), true),
            None => ("", false),
        };
        if !text.is_empty() {
            app.set_source_text(text.into());
            app.set_result_text("".into());
            if from_clipboard {
                self.hold("Clipboard text, not sent yet");
            } else {
                app.set_unsent(false);
                retranslate = true;
            }
        }
        if retranslate {
            self.translate_auto();
        }

        // Place it next to the cursor, without going off screen.
        // Real window size (known since the warm-up show), in physical pixels.
        let size = app.window().size();
        let (w, h) = (size.width as i32, size.height as i32);
        let area = win::work_area_at(cursor.0, cursor.1);
        let mut x = cursor.0 + 12;
        let mut y = cursor.1 + 18;
        if x + w > area.right {
            x = area.right - w - 8;
        }
        if y + h > area.bottom {
            y = cursor.1 - h - 12;
        }
        x = x.max(area.left + 8);
        y = y.max(area.top + 8);
        app.window().set_position(PhysicalPosition::new(x, y));

        // Windows may have switched themes while the popup was hidden.
        self.apply_theme();
        let _ = app.show();
        if let Some(h) = hwnd(app) {
            app.set_translucent(win::style_popup(h, true));
            win::bring_to_front(h);
        }
        app.invoke_focus_view();

        // Close the popup when the user clicks elsewhere (unless it is pinned).
        self.seen_focus.set(false);
        self.shown_at.set(Instant::now());
        let weak = Rc::downgrade(self);
        self.watch
            .start(TimerMode::Repeated, Duration::from_millis(150), move || {
                let Some(st) = weak.upgrade() else { return };
                if win::foreground_is_ours() {
                    st.seen_focus.set(true);
                } else if st.seen_focus.get()
                    && !st.app.get_pinned()
                    && !st.app.get_settings_open()
                    && st.shown_at.get().elapsed() > Duration::from_millis(800)
                {
                    st.hide_popup();
                }
            });
    }

    /// The popup just opened without the selection, which may still come.
    fn await_selection(&self) {
        let latest = self.latest.load(Ordering::SeqCst);
        *self.awaiting.borrow_mut() = Some((latest, self.app.get_source_text()));
    }

    /// Translates a selection that came after the popup opened, unless the user closed the
    /// popup or worked on another text in the meantime.
    fn show_late_selection(&self, text: &str) {
        let app = &self.app;
        let expected = Some((self.latest.load(Ordering::SeqCst), app.get_source_text()));
        let text = text.trim();
        if self.awaiting.take() != expected || text.is_empty() {
            return;
        }
        app.set_source_text(text.into());
        app.set_result_text("".into());
        app.set_unsent(false);
        self.translate_auto();
        app.invoke_select_unsent();
    }

    /// Registers a new global hotkey. On failure, the previous one is restored.
    /// The config is left unchanged.
    fn register_hotkey(&self, label: &str) -> Result<(), String> {
        let hk = parse_hotkey(label).ok_or("Unsupported shortcut (it needs Ctrl, Alt or Win)")?;
        let old = self.current_hotkey.take();
        if let Some(o) = old {
            let _ = self.hotkeys.unregister(o);
        }
        if self.hotkeys.register(hk).is_err() {
            if let Some(o) = old {
                let _ = self.hotkeys.register(o);
                self.current_hotkey.set(Some(o));
            }
            return Err(format!("{label} is already used by another application"));
        }
        self.current_hotkey.set(Some(hk));
        self.app.set_hotkey_text(label.into());
        self.open_item.set_text(format!("Open\t{label}"));
        Ok(())
    }

    fn hide_popup(&self) {
        self.watch.stop();
        self.awaiting.take();
        // Popup closed while recording a hotkey: restore the current one.
        if self.app.get_recording() {
            self.app.set_recording(false);
            if let Some(hk) = self.current_hotkey.get() {
                let _ = self.hotkeys.register(hk);
            }
        }
        let _ = self.app.hide();
    }
}

/// Captures the selection of the foreground application and opens the popup with it.
fn translate_selection() {
    // Set while the clipboard holds a selection being captured. A second capture started
    // meanwhile would save that as the user's clipboard, and restore it instead.
    static CAPTURING: AtomicBool = AtomicBool::new(false);
    static COUNT: AtomicU64 = AtomicU64::new(0);
    if CAPTURING.swap(true, Ordering::SeqCst) {
        return;
    }
    let id = COUNT.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        let cursor = win::cursor_pos();
        let (captured, pending) = win::capture_selection();
        CAPTURING.store(false, Ordering::SeqCst);
        let may_come = pending.is_some();
        let _ = slint::invoke_from_event_loop(move || {
            with_state(|st| {
                st.show_popup(captured, cursor, false);
                if may_come {
                    st.await_selection();
                }
            })
        });

        // Too slow to copy in time: the popup is open, and gets the selection when it comes.
        // Pressing the hotkey again gives up on it.
        let Some(pending) = pending else { return };
        if pending.arrived(|| COUNT.load(Ordering::SeqCst) != id)
            && !CAPTURING.swap(true, Ordering::SeqCst)
        {
            let text = pending.take();
            CAPTURING.store(false, Ordering::SeqCst);
            if let Some(text) = text {
                let _ = slint::invoke_from_event_loop(move || {
                    with_state(|st| st.show_late_selection(&text))
                });
            }
        }
    });
}

// ---------------------------------------------------------------- tray icon

fn tray_icon_image() -> tray_icon::Icon {
    const S: u32 = 32;
    let mut px = vec![0u8; (S * S * 4) as usize];
    for y in 0..S {
        for x in 0..S {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            // Rounded square (radius 7)
            let r = 7.0;
            let cx = fx.clamp(r, S as f32 - r);
            let cy = fy.clamp(r, S as f32 - r);
            let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
            let alpha = (r + 0.5 - d).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                continue;
            }
            // White "lines of text"
            let line = |y0: f32, x1: f32| fy >= y0 && fy < y0 + 3.0 && fx >= 8.0 && fx < x1;
            let white = line(10.0, 24.0) || line(16.0, 20.0) || line(22.0, 22.0);
            let (rr, gg, bb) = if white {
                (255, 255, 255)
            } else {
                (0x0F, 0x6C, 0xBD)
            };
            let i = ((y * S + x) * 4) as usize;
            px[i..i + 4].copy_from_slice(&[rr, gg, bb, (alpha * 255.0) as u8]);
        }
    }
    tray_icon::Icon::from_rgba(px, S, S).expect("tray icon")
}

// ---------------------------------------------------------------- main

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if !win::single_instance() {
        // Already running (maybe hidden in the notification area): ask it to show itself.
        win::signal_existing_instance();
        return Ok(());
    }
    let background = std::env::args().any(|a| a == "--background");

    let app = AppWindow::new()?;
    let config = load_config();

    let names: Vec<SharedString> = LANGS.iter().map(|(_, n)| SharedString::from(*n)).collect();
    app.set_languages(ModelRc::new(VecModel::from(names)));
    app.set_source_languages(source_model("Detect language"));
    app.set_hotkey_text(config.hotkey.clone().into());

    // Network worker
    let (tx, rx) = channel::<Job>();
    let latest = Arc::new(AtomicU64::new(0));
    {
        let ui = app.as_weak();
        let latest = latest.clone();
        std::thread::spawn(move || worker(rx, ui, latest));
    }

    let key = win::cred_read().unwrap_or_default();
    let has_key = !key.trim().is_empty();
    if has_key {
        let _ = tx.send(Job::SetKey(key));
    }

    // Global hotkey manager and menu item, created before the state that owns them.
    let hotkeys = GlobalHotKeyManager::new()?;
    let open_item = MenuItem::new(format!("Open\t{}", config.hotkey), true, None);

    // Start with Windows: enabled by default on first run,
    // and the executable path is refreshed in case it was moved.
    let first_run = !has_key && config_path().map(|p| !p.exists()).unwrap_or(true);
    if first_run || win::autostart_enabled() {
        win::set_autostart(true);
    }
    // Create the config file on the first launch, so that the next one is not a first run.
    // An existing file is never rewritten here.
    if config_path().is_some_and(|p| !p.exists()) {
        save_config(&config);
    }

    let state = Rc::new(State {
        app: app.clone_strong(),
        jobs: tx,
        latest,
        config: RefCell::new(config),
        has_key: Cell::new(has_key),
        debounce: Timer::default(),
        watch: Timer::default(),
        copied: Timer::default(),
        seen_focus: Cell::new(false),
        shown_at: Cell::new(Instant::now()),
        hotkeys,
        current_hotkey: Cell::new(None),
        open_item: open_item.clone(),
        detect_row: RefCell::new(String::new()),
        last: RefCell::new(None),
        awaiting: RefCell::new(None),
    });
    state.set_detected(None);
    state.reset_languages();
    state.sync_settings();
    state.apply_theme();
    // Deferred, so that it runs after winit's own handling of the change.
    win::on_setting_change(|| {
        let _ = slint::invoke_from_event_loop(|| with_state(|st| st.apply_theme()));
    });
    // If the saved hotkey is taken, fall back to the default one for this session only:
    // the saved one may be free again at the next start.
    let hk_label = state.config.borrow().hotkey.clone();
    if state.register_hotkey(&hk_label).is_err() {
        let error = if hk_label != DEFAULT_HOTKEY && state.register_hotkey(DEFAULT_HOTKEY).is_ok() {
            format!("{hk_label} is taken: using {DEFAULT_HOTKEY}")
        } else {
            "Hotkey unavailable: pick another one".to_string()
        };
        app.set_hotkey_error(error.into());
    }
    STATE.with(|s| *s.borrow_mut() = Some(state.clone()));

    // ---- UI callbacks
    let weak = Rc::downgrade(&state);
    app.on_source_edited(move |text| {
        let Some(st) = weak.upgrade() else { return };
        if st.app.get_unsent() {
            st.app.set_unsent(false);
            st.app.set_status("".into());
        }
        if text.chars().count() > MAX_AUTO_CHARS {
            st.translate_auto(); // puts it on hold: no need to wait for a pause
            return;
        }
        let w = Rc::downgrade(&st);
        st.debounce.start(
            TimerMode::SingleShot,
            Duration::from_millis(350),
            move || {
                if let Some(st) = w.upgrade() {
                    st.translate_auto();
                }
            },
        );
    });

    let weak = Rc::downgrade(&state);
    app.on_languages_changed(move || {
        if let Some(st) = weak.upgrade() {
            st.translate_unless_held();
        }
    });

    let weak = Rc::downgrade(&state);
    app.on_translate_clicked(move || {
        if let Some(st) = weak.upgrade() {
            st.translate_now();
        }
    });

    let weak = Rc::downgrade(&state);
    app.on_swap_languages(move || {
        let Some(st) = weak.upgrade() else { return };
        let app = &st.app;
        let result = app.get_result_text();
        // Languages of the text on screen, or the selected ones if there is no translation.
        let (from, to) = match st.last.borrow().clone() {
            Some(langs) if !result.is_empty() => langs,
            _ => {
                let source = source_code(app.get_source_index());
                if source.is_empty() {
                    return; // nothing detected yet
                }
                (source, target_code(app.get_target_index()).to_string())
            }
        };
        let preferred = st.config.borrow().target.clone();
        let Some(new_target) = target_index_for(lang_base(&from), &preferred) else {
            return; // detected language missing from the target list
        };
        app.set_source_index(source_index(lang_base(&to)) as i32);
        app.set_target_index(new_target as i32);
        if !result.is_empty() {
            app.set_source_text(result);
            app.set_unsent(false);
        }
        st.translate_unless_held();
    });

    let weak = Rc::downgrade(&state);
    app.on_settings_opened(move || {
        if let Some(st) = weak.upgrade() {
            st.sync_settings();
            st.refresh_usage();
        }
    });

    let weak = Rc::downgrade(&state);
    app.on_copy_result(move || {
        let Some(st) = weak.upgrade() else { return };
        if let Ok(mut c) = arboard::Clipboard::new() {
            let _ = c.set_text(st.app.get_result_text().to_string());
            st.app.set_copied(true);
            let w = st.app.as_weak();
            st.copied.start(
                TimerMode::SingleShot,
                Duration::from_millis(1200),
                move || {
                    if let Some(a) = w.upgrade() {
                        a.set_copied(false);
                    }
                },
            );
        }
    });

    let weak = Rc::downgrade(&state);
    app.on_dismiss(move || {
        if let Some(st) = weak.upgrade() {
            st.hide_popup();
        }
    });

    let weak = Rc::downgrade(&state);
    app.on_save_settings(move || {
        let Some(st) = weak.upgrade() else { return };
        // A new key is checked right away, and an empty field removes the key: the settings
        // stay open to show the result.
        let key = st.app.get_api_key().trim().to_string();
        let key_changed = key != win::cred_read().unwrap_or_default().trim();
        let mut key_saved = false;
        if key_changed {
            if key.is_empty() {
                let removed = win::cred_delete();
                if removed {
                    let _ = st.jobs.send(Job::SetKey(key));
                    st.has_key.set(false);
                }
                st.app.set_usage_is_error(!removed);
                st.app.set_usage_text(
                    if removed {
                        "API key removed"
                    } else {
                        "The key could not be removed from Credential Manager"
                    }
                    .into(),
                );
            } else if win::cred_write(&key) {
                key_saved = true;
                let _ = st.jobs.send(Job::SetKey(key));
                let _ = st.jobs.send(Job::Usage);
                st.has_key.set(true);
                st.app.set_usage_is_error(false);
                st.app.set_usage_text("Checking the key…".into());
            } else {
                st.app.set_usage_is_error(true);
                st.app
                    .set_usage_text("The key could not be saved in Credential Manager".into());
            }
        }
        win::set_autostart(st.app.get_autostart());
        let source = source_code(st.app.get_default_source_index());
        let target = target_code(st.app.get_default_target_index()).to_string();
        let defaults_changed = {
            let mut cfg = st.config.borrow_mut();
            let changed = cfg.source != source || cfg.target != target;
            cfg.source = source;
            cfg.target = target;
            cfg.secondary = target_code(st.app.get_secondary_index()).to_string();
            let theme = usize::try_from(st.app.get_theme_index()).unwrap_or(0);
            cfg.theme = THEMES.get(theme).unwrap_or(&THEMES[0]).to_string();
            changed
        };
        save_config(&st.config.borrow());
        st.apply_theme();
        let languages_changed = defaults_changed && st.reset_languages();
        if !key_changed {
            st.app.set_settings_open(false);
        }
        // Each translation counts against the monthly quota: only do it again for other
        // languages, or after an error that the new key may solve.
        if languages_changed || (key_saved && st.app.get_status_is_error()) {
            st.translate_auto();
        }
    });

    // ---- recording a new hotkey
    let weak = Rc::downgrade(&state);
    app.on_recording_changed(move |recording| {
        let Some(st) = weak.upgrade() else { return };
        st.app.set_hotkey_error("".into());
        // While recording, release the current hotkey so it can be typed again.
        if recording {
            st.app
                .set_recording_text(hotkey_label(&win::pressed_modifiers(), "…").into());
            if let Some(hk) = st.current_hotkey.get() {
                let _ = st.hotkeys.unregister(hk);
            }
        } else if let Some(hk) = st.current_hotkey.get() {
            let _ = st.hotkeys.register(hk);
        }
    });

    // Shows the modifiers held so far while recording ("Ctrl+Alt+…").
    let weak_app = app.as_weak();
    app.on_recording_keys_changed(move || {
        if let Some(a) = weak_app.upgrade() {
            a.set_recording_text(hotkey_label(&win::pressed_modifiers(), "…").into());
        }
    });

    let weak = Rc::downgrade(&state);
    app.on_hotkey_recorded(move || {
        let Some(st) = weak.upgrade() else {
            return false;
        };
        // Read from the physical keys: the typed text, and the modifiers Slint reports,
        // depend on the keyboard layout (AltGr).
        let Some(pressed) = win::pressed_hotkey() else {
            st.app
                .set_hotkey_error("Unsupported key (letter, digit, Space or F1-F12)".into());
            return false;
        };
        let label = hotkey_label(&pressed.modifiers, &pressed.key);
        if let Some(c) = pressed.altgr_char {
            st.app
                .set_hotkey_error(format!("{label} types \"{c}\" on this keyboard").into());
            return false;
        }
        // The old hotkey was released when recording started: register it again
        // so that register_hotkey can restore it on failure.
        if let Some(hk) = st.current_hotkey.get() {
            let _ = st.hotkeys.register(hk);
        }
        match st.register_hotkey(&label) {
            Ok(()) => {
                st.app.set_hotkey_error("".into());
                st.config.borrow_mut().hotkey = label;
                save_config(&st.config.borrow());
                true
            }
            Err(e) => {
                if let Some(hk) = st.current_hotkey.get() {
                    let _ = st.hotkeys.unregister(hk);
                }
                st.app.set_hotkey_error(e.into());
                false
            }
        }
    });

    // ---- global hotkey
    GlobalHotKeyEvent::set_event_handler(Some(|e: GlobalHotKeyEvent| {
        if e.state != HotKeyState::Pressed {
            return;
        }
        if win::foreground_is_ours() {
            // Already open and focused: the hotkey closes it.
            let _ = slint::invoke_from_event_loop(|| with_state(|st| st.hide_popup()));
            return;
        }
        translate_selection();
    }));

    // ---- notification area icon
    let menu = Menu::new();
    let settings_item = MenuItem::new("Settings", true, None);
    let quit_item = MenuItem::new("Quit", true, None);
    menu.append_items(&[
        &open_item,
        &settings_item,
        &PredefinedMenuItem::separator(),
        &quit_item,
    ])?;
    let (open_id, settings_id, quit_id) = (
        open_item.id().clone(),
        settings_item.id().clone(),
        quit_item.id().clone(),
    );

    let _tray = TrayIconBuilder::new()
        .with_icon(tray_icon_image())
        .with_tooltip("Glose - DeepL translator")
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()?;

    MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
        let id = e.id;
        let (open_id, settings_id, quit_id) =
            (open_id.clone(), settings_id.clone(), quit_id.clone());
        let cursor = win::cursor_pos();
        let _ = slint::invoke_from_event_loop(move || {
            if id == quit_id {
                let _ = slint::quit_event_loop();
            } else if id == settings_id {
                with_state(|st| st.show_popup(None, cursor, true));
            } else if id == open_id {
                with_state(|st| st.show_popup(None, cursor, false));
            }
        });
    })));

    TrayIconEvent::set_event_handler(Some(|e: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = e
        {
            let cursor = win::cursor_pos();
            let _ = slint::invoke_from_event_loop(move || {
                with_state(|st| st.show_popup(None, cursor, false))
            });
        }
    }));

    // ---- renderer warm-up: show off screen then hide,
    // so that the first real opening is instant.
    app.window()
        .set_position(PhysicalPosition::new(-32000, -32000));
    app.show()?;
    if let Some(h) = hwnd(&app) {
        app.set_translucent(win::style_popup(h, true));
    }
    app.hide()?;

    // Launching the executable again while it runs shows the popup.
    win::listen_for_other_instances(|| {
        let cursor = win::cursor_pos();
        let _ = slint::invoke_from_event_loop(move || {
            with_state(|st| st.show_popup(None, cursor, false))
        });
    });

    // First run without a key: open the settings right away.
    if !has_key && !background {
        let cursor = win::cursor_pos();
        state.show_popup(None, cursor, false);
    }

    slint::run_event_loop_until_quit()?;
    Ok(())
}
