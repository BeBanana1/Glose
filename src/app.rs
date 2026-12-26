//! The popup and its state: what the UI shows, and what its controls do.

use crate::config::{Config, THEMES, save_config, theme_index};
use crate::hotkey::{hotkey_label, parse_hotkey};
use crate::languages::*;
use crate::worker::{Job, Outcome, fmt_num};
use crate::{AppWindow, win};
use global_hotkey::GlobalHotKeyManager;
use global_hotkey::hotkey::HotKey;
use slint::{ComponentHandle, PhysicalPosition, SharedString, Timer, TimerMode};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};
use tray_icon::menu::MenuItem;

/// Longest text translated without asking first. A whole document selected by mistake
/// could use up the monthly quota.
const MAX_AUTO_CHARS: usize = 5000;

/// The popup stays open at least this long: the focus may still move around when it opens.
const MIN_OPEN: Duration = Duration::from_millis(800);

/// From the cursor to the popup, right and down, in physical pixels.
const CURSOR_GAP: (i32, i32) = (12, 18);
/// Between the popup and the edges of the work area, when it would not fit otherwise.
const SCREEN_MARGIN: i32 = 8;

pub struct State {
    pub app: AppWindow,
    jobs: Sender<Job>,
    latest: Arc<AtomicU64>,
    config: RefCell<Config>,
    pub has_key: Cell<bool>,
    debounce: Timer,
    /// Runs once, to check whether the user left the popup.
    leave_check: Timer,
    copied: Timer,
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

pub fn with_state(f: impl FnOnce(&Rc<State>)) {
    STATE.with(|s| {
        if let Some(st) = s.borrow().as_ref() {
            f(st)
        }
    });
}

pub fn hwnd(app: &AppWindow) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = app.window().window_handle();
    let wh = handle.window_handle().ok()?;
    match wh.as_raw() {
        RawWindowHandle::Win32(w) => Some(w.hwnd.get()),
        _ => None,
    }
}

impl State {
    pub fn new(
        app: &AppWindow,
        jobs: Sender<Job>,
        latest: Arc<AtomicU64>,
        config: Config,
        has_key: bool,
        hotkeys: GlobalHotKeyManager,
        open_item: MenuItem,
    ) -> Rc<Self> {
        let state = Rc::new(Self {
            app: app.clone_strong(),
            jobs,
            latest,
            config: RefCell::new(config),
            has_key: Cell::new(has_key),
            debounce: Timer::default(),
            leave_check: Timer::default(),
            copied: Timer::default(),
            shown_at: Cell::new(Instant::now()),
            hotkeys,
            current_hotkey: Cell::new(None),
            open_item,
            detect_row: RefCell::new(String::new()),
            last: RefCell::new(None),
            awaiting: RefCell::new(None),
        });
        STATE.with(|s| *s.borrow_mut() = Some(state.clone()));
        state
    }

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

    /// Replaces the source text with a new one, and clears what belonged to the previous one.
    fn load_text(&self, text: &str) {
        self.app.set_source_text(text.into());
        self.app.set_result_text("".into());
        self.app.set_unsent(false);
        self.set_detected(None);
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

    pub fn translate_now(&self) {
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
        let sent = self.jobs.send(Job::Translate {
            seq,
            text,
            source,
            target: target.to_string(),
            secondary,
        });
        if sent.is_err() {
            // The worker thread is gone: say so instead of waiting for it forever.
            self.show_result(seq, Err("Internal error, please restart Glose".into()));
        }
    }

    pub fn show_result(&self, seq: u64, result: Result<Outcome, String>) {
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
    pub fn set_detected(&self, code: Option<&str>) {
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
    pub fn reset_languages(&self) -> bool {
        let cfg = self.config.borrow();
        let source = source_index(&cfg.source) as i32;
        let target = lang_index(&cfg.target) as i32;
        let changed =
            self.app.get_source_index() != source || self.app.get_target_index() != target;
        self.app.set_source_index(source);
        self.app.set_target_index(target);
        changed
    }

    /// Fills the settings view, each time it comes on screen, dropping unsaved edits. The API
    /// key is not kept there the rest of the time.
    fn open_settings(&self) {
        self.app
            .set_api_key(win::cred_read().unwrap_or_default().into());
        self.app.set_save_error("".into());
        self.app.set_autostart(win::autostart_enabled());
        let cfg = self.config.borrow();
        self.app
            .set_default_source_index(source_index(&cfg.source) as i32);
        self.app
            .set_default_target_index(lang_index(&cfg.target) as i32);
        self.app
            .set_secondary_index(lang_index(&cfg.secondary) as i32);
        self.app.set_theme_index(theme_index(&cfg.theme) as i32);
        // The characters used this month.
        let _ = self.jobs.send(Job::Usage);
    }

    /// Applies the theme from the config to the UI colors and to the backdrop tint.
    /// "system" is read from the Windows setting each time, so that both always agree,
    /// even after Windows switched themes while Glose was running.
    pub fn apply_theme(&self) {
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

    /// Shows the popup next to `cursor`, or where it already is if it is pinned. It opens on
    /// the settings if `settings` is true or there is no API key yet, otherwise on the
    /// translation view, whichever view was open before.
    /// A captured selection is translated right away. Clipboard text is only shown: it is
    /// sent to DeepL when the user asks for it.
    pub fn show_popup(
        self: &Rc<Self>,
        captured: Option<win::Captured>,
        cursor: (i32, i32),
        settings: bool,
    ) {
        let app = &self.app;
        self.awaiting.take();
        self.leave_check.stop();
        let visible = app.window().is_visible();
        let settings = settings || !self.has_key.get();
        if settings && app.get_settings_open() && !visible {
            // Hidden on the settings and shown on them again: `settings-opened` is not called.
            self.open_settings();
        }
        app.set_settings_open(settings);
        let (text, from_clipboard) = match &captured {
            Some(win::Captured::Selection(t)) => (t.trim(), false),
            Some(win::Captured::Clipboard(t)) => (t.trim(), true),
            Some(win::Captured::ClipboardTooLarge) | None => ("", false),
        };
        // Each new opening starts from the default languages. On the settings, the previous
        // translation stays as it was: doing it again would use up the quota for nothing.
        let mut retranslate = !visible && (!settings || !text.is_empty()) && self.reset_languages();
        if !text.is_empty() {
            self.load_text(text);
            if from_clipboard {
                self.hold("Clipboard text, not sent yet");
            } else {
                retranslate = true;
            }
        }
        if matches!(captured, Some(win::Captured::ClipboardTooLarge)) {
            // Not the previous text, which is not what the user selected.
            self.load_text("");
            self.translate_now(); // drops any translation still in flight
            app.set_status_is_error(true);
            app.set_status(
                "Too much data on the clipboard: copy the text with Ctrl+C first".into(),
            );
        } else if retranslate {
            self.translate_auto();
        }

        // A pinned popup stays where the user put it.
        if !(visible && app.get_pinned()) {
            self.place_near(cursor);
        }

        // Windows may have switched themes while the popup was hidden.
        self.apply_theme();
        let _ = app.show();
        if let Some(h) = hwnd(app) {
            app.set_translucent(win::style_popup(h, true));
            win::bring_to_front(h);
        }
        app.invoke_focus_view();

        self.shown_at.set(Instant::now());
    }

    /// Places the popup next to the cursor, without going off screen.
    fn place_near(&self, cursor: (i32, i32)) {
        let window = self.app.window();
        let (mut x, mut y) = (cursor.0 + CURSOR_GAP.0, cursor.1 + CURSOR_GAP.1);
        if let Some(monitor) = win::monitor_at(cursor.0, cursor.1) {
            // The window still has the scale of the monitor it was on. Windows resizes it for
            // the new one once it gets there.
            let size = window
                .size()
                .to_logical(window.scale_factor())
                .to_physical(monitor.scale);
            (x, y) = popup_position(cursor, (size.width as i32, size.height as i32), &monitor);
        }
        window.set_position(PhysicalPosition::new(x, y));
    }

    /// Another application came to the foreground: closes the popup, unless it is pinned or
    /// on the settings, or the focus comes back in the meantime.
    pub fn close_if_left(self: &Rc<Self>) {
        // The popup also loses the focus by closing.
        if !self.app.window().is_visible() {
            return;
        }
        let wait = MIN_OPEN
            .saturating_sub(self.shown_at.get().elapsed())
            .max(Duration::from_millis(50));
        let weak = Rc::downgrade(self);
        self.leave_check
            .start(TimerMode::SingleShot, wait, move || {
                let Some(st) = weak.upgrade() else { return };
                if !win::foreground_is_ours() && !st.app.get_pinned() && !st.app.get_settings_open()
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
        self.load_text(text);
        self.translate_auto();
        app.invoke_select_unsent();
    }

    /// True if the result on screen is the translation of the text on screen. The previous
    /// one stays there while the user types, during a request and after an error.
    fn result_is_current(&self) -> bool {
        !self.app.get_result_text().is_empty()
            && !self.app.get_unsent()
            && !self.app.get_busy()
            && !self.app.get_status_is_error()
            && !self.debounce.running()
    }

    /// Copies the result, and says so on the button for a moment. Returns true if it worked.
    fn copy_result(&self) -> bool {
        if !win::set_clipboard_text(&self.app.get_result_text()) {
            return false;
        }
        self.app.set_copied(true);
        let w = self.app.as_weak();
        self.copied.start(
            TimerMode::SingleShot,
            Duration::from_millis(1200),
            move || {
                if let Some(a) = w.upgrade() {
                    a.set_copied(false);
                }
            },
        );
        true
    }

    /// Registers a new global hotkey. On failure, the previous one is restored.
    /// The config is left unchanged.
    pub fn register_hotkey(&self, label: &str) -> Result<(), String> {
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

    pub fn hide_popup(&self) {
        self.leave_check.stop();
        self.awaiting.take();
        // Popup closed while recording a hotkey: restore the current one.
        if self.app.get_recording() {
            self.app.set_recording(false);
            if let Some(hk) = self.current_hotkey.get() {
                let _ = self.hotkeys.register(hk);
            }
        }
        // The settings may stay open in the hidden popup, but without the key.
        self.app.set_api_key("".into());
        let _ = self.app.hide();
    }
}

/// Top left corner of a popup of this size (in the physical pixels of the monitor): below the
/// cursor and to its right, or on the other side if there is no room, and always within the
/// work area.
fn popup_position(cursor: (i32, i32), size: (i32, i32), monitor: &win::Monitor) -> (i32, i32) {
    let (w, h) = size;
    // Last position that leaves a margin on the far side.
    let (max_x, max_y) = (
        monitor.right - w - SCREEN_MARGIN,
        monitor.bottom - h - SCREEN_MARGIN,
    );
    let mut x = cursor.0 + CURSOR_GAP.0;
    let mut y = cursor.1 + CURSOR_GAP.1;
    if x + w > monitor.right {
        x = max_x;
    }
    if y + h > monitor.bottom {
        // The cursor may be lower than the work area, on the taskbar.
        y = (cursor.1 - h - 12).min(max_y);
    }
    // The near side wins on a monitor too small for the popup: the header stays in reach.
    (
        x.max(monitor.left + SCREEN_MARGIN),
        y.max(monitor.top + SCREEN_MARGIN),
    )
}

/// Captures the selection of the foreground application and opens the popup with it.
pub fn translate_selection() {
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

/// Connects the callbacks of the UI.
pub fn connect_callbacks(state: &Rc<State>) {
    let app = &state.app;
    let weak = Rc::downgrade(state);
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

    let weak = Rc::downgrade(state);
    app.on_languages_changed(move || {
        if let Some(st) = weak.upgrade() {
            st.translate_unless_held();
        }
    });

    let weak = Rc::downgrade(state);
    app.on_translate_clicked(move || {
        if let Some(st) = weak.upgrade() {
            st.translate_now();
        }
    });

    let weak = Rc::downgrade(state);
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

    let weak = Rc::downgrade(state);
    app.on_settings_opened(move || {
        if let Some(st) = weak.upgrade() {
            st.open_settings();
        }
    });

    let weak = Rc::downgrade(state);
    app.on_copy_result(move || {
        if let Some(st) = weak.upgrade() {
            st.copy_result();
        }
    });

    let weak = Rc::downgrade(state);
    app.on_copy_and_close(move || {
        let Some(st) = weak.upgrade() else { return };
        if st.result_is_current() && st.copy_result() && !st.app.get_pinned() {
            st.hide_popup();
        }
    });

    let weak = Rc::downgrade(state);
    app.on_dismiss(move || {
        if let Some(st) = weak.upgrade() {
            st.hide_popup();
        }
    });

    let weak = Rc::downgrade(state);
    app.on_save_settings(move || {
        let Some(st) = weak.upgrade() else { return };
        // What could not be saved. The settings stay open to show it.
        let mut errors = Vec::new();
        // A new key is checked right away, and an empty field removes the key: the settings
        // stay open to show the result.
        let key = st.app.get_api_key().trim().to_string();
        let key_changed = key != win::cred_read().unwrap_or_default().trim();
        let mut key_saved = false;
        if key_changed {
            if key.is_empty() {
                if win::cred_delete() {
                    let _ = st.jobs.send(Job::SetKey(key));
                    st.has_key.set(false);
                    st.app.set_usage_is_error(false);
                    st.app.set_usage_text("API key removed".into());
                } else {
                    errors.push("The key could not be removed from Credential Manager");
                }
            } else if win::cred_write(&key) {
                key_saved = true;
                let _ = st.jobs.send(Job::SetKey(key));
                let _ = st.jobs.send(Job::Usage);
                st.has_key.set(true);
                st.app.set_usage_is_error(false);
                st.app.set_usage_text("Checking the key…".into());
            } else {
                errors.push("The key could not be saved in Credential Manager");
            }
        }
        if !win::set_autostart(st.app.get_autostart()) {
            errors.push("\"Start Glose with Windows\" could not be changed");
        }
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
        if !save_config(&st.config.borrow()) {
            errors.push("The settings could not be written to config.json");
        }
        // There is only room for one.
        st.app
            .set_save_error(errors.first().copied().unwrap_or_default().into());
        st.apply_theme();
        let languages_changed = defaults_changed && st.reset_languages();
        if !key_changed && errors.is_empty() {
            st.app.set_settings_open(false);
        }
        // Each translation counts against the monthly quota: only do it again for other
        // languages, or after an error that the new key may solve.
        if languages_changed || (key_saved && st.app.get_status_is_error()) {
            st.translate_auto();
        }
    });

    // ---- recording a new hotkey
    let weak = Rc::downgrade(state);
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

    let weak = Rc::downgrade(state);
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
                if !save_config(&st.config.borrow()) {
                    st.app
                        .set_hotkey_error("Not saved: config.json cannot be written".into());
                }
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
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Size of the popup at 100%.
    const SIZE: (i32, i32) = (500, 424);

    /// Full HD monitor at 100%, with a taskbar of 48 pixels.
    const MONITOR: win::Monitor = win::Monitor {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1032,
        scale: 1.0,
    };

    #[test]
    fn the_popup_opens_below_the_cursor() {
        assert_eq!(popup_position((300, 200), SIZE, &MONITOR), (312, 218));
    }

    #[test]
    fn the_popup_opens_above_the_cursor_near_the_bottom() {
        assert_eq!(popup_position((300, 900), SIZE, &MONITOR), (312, 464));
    }

    #[test]
    fn the_popup_stays_in_the_work_area() {
        let (w, h) = SIZE;
        // The second monitor is on the left of the first one, and higher.
        let left = win::Monitor {
            left: -2560,
            top: -300,
            right: 0,
            bottom: 1092,
            scale: 1.0,
        };
        for m in [&MONITOR, &left] {
            // Up to the last pixel, taskbar included.
            for cx in (m.left..m.right).step_by(7).chain([m.right - 1]) {
                for cy in (m.top..m.bottom + 48).step_by(7).chain([m.bottom + 47]) {
                    let (x, y) = popup_position((cx, cy), SIZE, m);
                    assert!(x >= m.left && x + w <= m.right, "x = {x} at {cx}, {cy}");
                    assert!(y >= m.top && y + h <= m.bottom, "y = {y} at {cx}, {cy}");
                }
            }
        }
    }

    #[test]
    fn the_size_on_the_monitor_counts() {
        // At 200%, the same popup takes twice the pixels.
        let monitor = win::Monitor {
            left: 1920,
            top: 0,
            right: 5760,
            bottom: 2064,
            scale: 2.0,
        };
        let (x, y) = popup_position((5000, 1500), (1000, 848), &monitor);
        assert_eq!((x, y), (4752, 640));
    }

    #[test]
    fn the_header_stays_visible_on_a_monitor_too_small() {
        let monitor = win::Monitor {
            left: 0,
            top: 0,
            right: 480,
            bottom: 300,
            scale: 1.0,
        };
        assert_eq!(popup_position((240, 150), SIZE, &monitor), (8, 8));
    }
}
