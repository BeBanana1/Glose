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
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

slint::include_modules!();

const DEFAULT_HOTKEY: &str = "Ctrl+Alt+D";

fn default_hotkey() -> String {
    DEFAULT_HOTKEY.to_string()
}

/// Nom lisible d'une touche Slint (« d » -> « D », F1…F12, Espace…), ou None si non gérée.
fn key_name(text: &str) -> Option<String> {
    use slint::platform::Key;
    let c = text.chars().next()?;
    if text.chars().count() != 1 {
        return None;
    }
    if c.is_ascii_alphanumeric() {
        return Some(c.to_ascii_uppercase().to_string());
    }
    if c == ' ' {
        return Some("Espace".into());
    }
    let fkeys = [
        Key::F1,
        Key::F2,
        Key::F3,
        Key::F4,
        Key::F5,
        Key::F6,
        Key::F7,
        Key::F8,
        Key::F9,
        Key::F10,
        Key::F11,
        Key::F12,
    ];
    for (i, k) in fkeys.into_iter().enumerate() {
        if char::from(k) == c {
            return Some(format!("F{}", i + 1));
        }
    }
    None
}

/// « Ctrl+Alt+D » -> HotKey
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
    // Une lettre seule ou avec Maj seulement taperait du texte : on exige Ctrl, Alt ou Win.
    if !is_fkey && (mods - Modifiers::SHIFT).is_empty() {
        return None;
    }
    Some(HotKey::new(
        if mods.is_empty() { None } else { Some(mods) },
        code,
    ))
}

/// (code DeepL, nom affiché)
const LANGS: &[(&str, &str)] = &[
    ("FR", "Français"),
    ("EN-US", "Anglais (US)"),
    ("EN-GB", "Anglais (UK)"),
    ("DE", "Allemand"),
    ("ES", "Espagnol"),
    ("IT", "Italien"),
    ("PT-BR", "Portugais (BR)"),
    ("PT-PT", "Portugais (PT)"),
    ("NL", "Néerlandais"),
    ("PL", "Polonais"),
    ("RU", "Russe"),
    ("UK", "Ukrainien"),
    ("JA", "Japonais"),
    ("ZH-HANS", "Chinois (simplifié)"),
    ("KO", "Coréen"),
    ("AR", "Arabe"),
    ("SV", "Suédois"),
    ("DA", "Danois"),
    ("FI", "Finnois"),
    ("NB", "Norvégien"),
    ("CS", "Tchèque"),
    ("TR", "Turc"),
    ("EL", "Grec"),
    ("HU", "Hongrois"),
    ("RO", "Roumain"),
    ("ID", "Indonésien"),
];

fn lang_base(code: &str) -> &str {
    code.split('-').next().unwrap_or(code)
}

fn lang_index(code: &str) -> usize {
    LANGS.iter().position(|(c, _)| *c == code).unwrap_or(0)
}

/// Nom court d'une langue source détectée (« EN » -> « Anglais »).
fn detected_name(code: &str) -> String {
    let base = lang_base(code).to_uppercase();
    LANGS
        .iter()
        .find(|(c, _)| lang_base(c) == base)
        .map(|(_, n)| n.split(" (").next().unwrap_or(n).to_string())
        .unwrap_or(base)
}

// ---------------------------------------------------------------- config

#[derive(Serialize, Deserialize, Clone)]
struct Config {
    target: String,
    secondary: String,
    #[serde(default = "default_hotkey")]
    hotkey: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            target: "FR".into(),
            secondary: "EN-US".into(),
            hotkey: default_hotkey(),
        }
    }
}

fn config_path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("Glose").join("config.json"))
}

fn load_config() -> Config {
    config_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_config(c: &Config) {
    if let Some(p) = config_path() {
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(p, serde_json::to_string_pretty(c).unwrap());
    }
}

// ---------------------------------------------------------------- worker réseau

enum Job {
    SetKey(String),
    /// Ouvre la connexion TLS à l'avance si elle est probablement fermée.
    Warm,
    Usage,
    Translate {
        seq: u64,
        text: String,
        target: String,
        secondary: String,
    },
}

fn worker(rx: Receiver<Job>, ui: slint::Weak<AppWindow>, latest: Arc<AtomicU64>) {
    let mut client = deepl::DeepL::new();
    let mut last_net = Instant::now() - Duration::from_secs(3600);

    let post_usage = |r: Result<(u64, u64), String>, ui: &slint::Weak<AppWindow>| {
        let text = match r {
            Ok((used, limit)) => format!(
                "Ce mois-ci : {} / {} caractères",
                fmt_num(used),
                fmt_num(limit)
            ),
            Err(e) => e,
        };
        let _ = ui.upgrade_in_event_loop(move |app| app.set_usage_text(text.into()));
    };

    while let Ok(job) = rx.recv() {
        match job {
            Job::SetKey(k) => client.set_key(k),
            Job::Warm => {
                if client.has_key() && last_net.elapsed() > Duration::from_secs(25) {
                    let _ = client.usage();
                    last_net = Instant::now();
                }
            }
            Job::Usage => {
                if client.has_key() {
                    post_usage(client.usage(), &ui);
                    last_net = Instant::now();
                }
            }
            Job::Translate {
                seq,
                text,
                target,
                secondary,
            } => {
                if seq != latest.load(Ordering::SeqCst) {
                    continue; // une frappe plus récente l'a remplacé
                }
                let result = if !client.has_key() {
                    Err("Ajoute ta clé API DeepL dans les paramètres (⚙)".to_string())
                } else {
                    client.translate(&text, &target).and_then(|t| {
                        // Texte déjà dans la langue cible : on bascule sur la langue de secours.
                        if lang_base(&t.detected).eq_ignore_ascii_case(lang_base(&target))
                            && secondary != target
                        {
                            client
                                .translate(&text, &secondary)
                                .map(|t2| (t2, Some(secondary.clone())))
                        } else {
                            Ok((t, None))
                        }
                    })
                };
                last_net = Instant::now();
                let latest = latest.clone();
                let _ = ui.upgrade_in_event_loop(move |app| {
                    if seq != latest.load(Ordering::SeqCst) {
                        return;
                    }
                    app.set_busy(false);
                    match result {
                        Ok((t, fallback)) => {
                            app.set_result_text(t.text.into());
                            app.set_detected_lang(detected_name(&t.detected).into());
                            app.set_status_is_error(false);
                            let status = match fallback {
                                Some(code) => format!(
                                    "Déjà en {} → traduit en {}",
                                    detected_name(&t.detected).to_lowercase(),
                                    LANGS[lang_index(&code)].1.to_lowercase()
                                ),
                                None => {
                                    format!("{} caractères", app.get_source_text().chars().count())
                                }
                            };
                            app.set_status(status.into());
                        }
                        Err(e) => {
                            app.set_status_is_error(true);
                            app.set_status(e.into());
                        }
                    }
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
            out.push('\u{202F}');
        }
        out.push(ch);
    }
    out
}

// ---------------------------------------------------------------- état UI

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
    fn translate_now(&self) {
        self.debounce.stop();
        let text = self.app.get_source_text().to_string();
        if text.trim().is_empty() {
            self.app.set_result_text("".into());
            self.app.set_detected_lang("".into());
            self.app.set_status("".into());
            self.app.set_busy(false);
            return;
        }
        let seq = self.latest.fetch_add(1, Ordering::SeqCst) + 1;
        let cfg = self.config.borrow();
        self.app.set_busy(true);
        let _ = self.jobs.send(Job::Translate {
            seq,
            text,
            target: cfg.target.clone(),
            secondary: cfg.secondary.clone(),
        });
    }

    fn show_popup(self: &Rc<Self>, text: Option<String>, cursor: (i32, i32)) {
        let app = &self.app;
        if !self.has_key.get() {
            app.set_settings_open(true);
        }
        if let Some(t) = text {
            let t = t.trim().to_string();
            if !t.is_empty() {
                app.set_source_text(t.into());
                app.set_result_text("".into());
                self.translate_now();
            }
        }

        // Position près du curseur, sans dépasser de l'écran.
        let scale = app.window().scale_factor();
        let (w, h) = ((500.0 * scale) as i32, (380.0 * scale) as i32);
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

        let _ = app.show();
        if let Some(h) = hwnd(app) {
            app.set_translucent(win::style_popup(h, true));
            win::bring_to_front(h);
        }
        app.invoke_focus_source();

        // Ferme le popup quand on clique ailleurs (sauf s'il est épinglé).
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

    /// Active un nouveau raccourci global. En cas d'échec, l'ancien est remis.
    fn apply_hotkey(&self, label: &str) -> Result<(), String> {
        let hk = parse_hotkey(label)
            .ok_or("Combinaison non prise en charge (il faut Ctrl, Alt ou Win)")?;
        let old = self.current_hotkey.take();
        if let Some(o) = old {
            let _ = self.hotkeys.unregister(o);
        }
        if self.hotkeys.register(hk).is_err() {
            if let Some(o) = old {
                let _ = self.hotkeys.register(o);
                self.current_hotkey.set(Some(o));
            }
            return Err(format!(
                "{label} est déjà utilisé par une autre application"
            ));
        }
        self.current_hotkey.set(Some(hk));
        self.app.set_hotkey_text(label.into());
        self.open_item.set_text(format!("Ouvrir\t{label}"));
        self.config.borrow_mut().hotkey = label.to_string();
        save_config(&self.config.borrow());
        Ok(())
    }

    fn hide_popup(&self) {
        self.watch.stop();
        // Popup fermé en plein enregistrement : on remet le raccourci actuel.
        if self.app.get_recording() {
            self.app.set_recording(false);
            if let Some(hk) = self.current_hotkey.get() {
                let _ = self.hotkeys.register(hk);
            }
        }
        let _ = self.app.hide();
    }
}

// ---------------------------------------------------------------- icône

fn tray_icon_image() -> tray_icon::Icon {
    const S: u32 = 32;
    let mut px = vec![0u8; (S * S * 4) as usize];
    for y in 0..S {
        for x in 0..S {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            // Carré arrondi (rayon 7)
            let r = 7.0;
            let cx = fx.clamp(r, S as f32 - r);
            let cy = fy.clamp(r, S as f32 - r);
            let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
            let alpha = (r + 0.5 - d).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                continue;
            }
            // Deux « lignes de texte » blanches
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
    tray_icon::Icon::from_rgba(px, S, S).expect("icône")
}

// ---------------------------------------------------------------- main

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if !win::single_instance() {
        // Déjà lancée (peut-être cachée dans la zone de notification) : on lui demande de s'afficher.
        win::signal_existing_instance();
        return Ok(());
    }
    let background = std::env::args().any(|a| a == "--background");

    let app = AppWindow::new()?;
    let config = load_config();

    let names: Vec<SharedString> = LANGS.iter().map(|(_, n)| SharedString::from(*n)).collect();
    app.set_languages(ModelRc::new(VecModel::from(names)));
    app.set_target_index(lang_index(&config.target) as i32);
    app.set_secondary_index(lang_index(&config.secondary) as i32);
    app.set_hotkey_text(config.hotkey.clone().into());

    // Worker réseau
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
        app.set_api_key(key.clone().into());
        let _ = tx.send(Job::SetKey(key));
        let _ = tx.send(Job::Usage); // réveille aussi la connexion
    }

    // Raccourci global et menu, créés avant l'état qui les garde.
    let hotkeys = GlobalHotKeyManager::new()?;
    let open_item = MenuItem::new(format!("Ouvrir\t{}", config.hotkey), true, None);

    // Démarrage avec Windows : activé par défaut au premier lancement,
    // et chemin de l'exe remis à jour s'il a été déplacé.
    let first_run = !has_key && config_path().map(|p| !p.exists()).unwrap_or(true);
    if first_run || win::autostart_enabled() {
        win::set_autostart(true);
    }
    app.set_autostart(win::autostart_enabled());

    let state = Rc::new(State {
        app: app.clone_strong(),
        jobs: tx.clone(),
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
    });
    let hk_label = state.config.borrow().hotkey.clone();
    if state.apply_hotkey(&hk_label).is_err() && state.apply_hotkey(DEFAULT_HOTKEY).is_err() {
        app.set_hotkey_error("Raccourci indisponible : choisis-en un autre".into());
    }
    STATE.with(|s| *s.borrow_mut() = Some(state.clone()));

    // ---- callbacks UI
    let weak = Rc::downgrade(&state);
    app.on_source_edited(move |_| {
        let Some(st) = weak.upgrade() else { return };
        let w = Rc::downgrade(&st);
        st.debounce.start(
            TimerMode::SingleShot,
            Duration::from_millis(350),
            move || {
                if let Some(st) = w.upgrade() {
                    st.translate_now();
                }
            },
        );
    });

    let weak = Rc::downgrade(&state);
    app.on_target_changed(move |idx| {
        let Some(st) = weak.upgrade() else { return };
        st.config.borrow_mut().target = LANGS[idx as usize].0.to_string();
        save_config(&st.config.borrow());
        st.translate_now();
    });

    let weak = Rc::downgrade(&state);
    app.on_swap_languages(move || {
        let Some(st) = weak.upgrade() else { return };
        let detected = st.app.get_detected_lang().to_string();
        let result = st.app.get_result_text();
        if detected.is_empty() || result.is_empty() {
            return;
        }
        // Langue détectée -> nouvelle cible
        if let Some(idx) = LANGS.iter().position(|(_, n)| n.starts_with(&detected)) {
            st.app.set_target_index(idx as i32);
            st.config.borrow_mut().target = LANGS[idx].0.to_string();
            save_config(&st.config.borrow());
        }
        st.app.set_source_text(result);
        st.translate_now();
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

    let weak_app = app.as_weak();
    app.on_drag(move |dx, dy| {
        let Some(a) = weak_app.upgrade() else { return };
        let s = a.window().scale_factor();
        let p = a.window().position();
        a.window().set_position(PhysicalPosition::new(
            p.x + (dx * s) as i32,
            p.y + (dy * s) as i32,
        ));
    });

    let weak = Rc::downgrade(&state);
    app.on_save_settings(move || {
        let Some(st) = weak.upgrade() else { return };
        let key = st.app.get_api_key().trim().to_string();
        if !key.is_empty() {
            win::cred_write(&key);
            let _ = st.jobs.send(Job::SetKey(key));
            let _ = st.jobs.send(Job::Usage);
            st.has_key.set(true);
        }
        win::set_autostart(st.app.get_autostart());
        let sec = st.app.get_secondary_index() as usize;
        st.config.borrow_mut().secondary = LANGS[sec].0.to_string();
        save_config(&st.config.borrow());
        st.app.set_settings_open(false);
        st.translate_now();
    });

    // ---- enregistrement d'un nouveau raccourci
    let weak = Rc::downgrade(&state);
    app.on_recording_changed(move |recording| {
        let Some(st) = weak.upgrade() else { return };
        st.app.set_hotkey_error("".into());
        // Pendant l'enregistrement, on libère le raccourci actuel pour pouvoir le resaisir.
        if recording {
            if let Some(hk) = st.current_hotkey.get() {
                let _ = st.hotkeys.unregister(hk);
            }
        } else if let Some(hk) = st.current_hotkey.get() {
            let _ = st.hotkeys.register(hk);
        }
    });

    let weak = Rc::downgrade(&state);
    app.on_hotkey_recorded(move |text, ctrl, alt, shift, meta| {
        let Some(st) = weak.upgrade() else {
            return false;
        };
        let Some(key) = key_name(&text) else {
            st.app.set_hotkey_error(
                "Touche non prise en charge (lettre, chiffre, Espace ou F1-F12)".into(),
            );
            return false;
        };
        let mut parts = Vec::new();
        if ctrl {
            parts.push("Ctrl".to_string());
        }
        if alt {
            parts.push("Alt".to_string());
        }
        if shift {
            parts.push("Maj".to_string());
        }
        if meta {
            parts.push("Win".to_string());
        }
        parts.push(key);
        let label = parts.join("+");
        // L'ancien raccourci a été libéré au début de l'enregistrement : on le remet
        // pour que apply_hotkey puisse le restaurer en cas d'échec.
        if let Some(hk) = st.current_hotkey.get() {
            let _ = st.hotkeys.register(hk);
        }
        match st.apply_hotkey(&label) {
            Ok(()) => {
                st.app.set_hotkey_error("".into());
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

    // ---- raccourci global
    let jobs = tx.clone();
    GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
        if e.state != HotKeyState::Pressed {
            return;
        }
        if win::foreground_is_ours() {
            // Déjà ouvert et actif : le raccourci referme.
            let _ = slint::invoke_from_event_loop(|| with_state(|st| st.hide_popup()));
            return;
        }
        let _ = jobs.send(Job::Warm);
        std::thread::spawn(|| {
            let cursor = win::cursor_pos();
            let text = win::capture_selection();
            let _ =
                slint::invoke_from_event_loop(move || with_state(|st| st.show_popup(text, cursor)));
        });
    }));

    // ---- icône de la zone de notification
    let menu = Menu::new();
    let settings_item = MenuItem::new("Paramètres", true, None);
    let quit_item = MenuItem::new("Quitter", true, None);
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
        .with_tooltip("Glose — traduction DeepL")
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
                with_state(|st| {
                    st.app.set_settings_open(true);
                    st.show_popup(None, cursor);
                });
            } else if id == open_id {
                with_state(|st| st.show_popup(None, cursor));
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
            let _ =
                slint::invoke_from_event_loop(move || with_state(|st| st.show_popup(None, cursor)));
        }
    }));

    // ---- pré-chauffe du rendu : affiche hors écran puis cache,
    // pour que la première ouverture soit instantanée.
    app.window()
        .set_position(PhysicalPosition::new(-32000, -32000));
    app.show()?;
    if let Some(h) = hwnd(&app) {
        app.set_translucent(win::style_popup(h, true));
    }
    app.hide()?;

    // Relancer l'exe alors qu'il tourne déjà : on affiche le popup.
    win::listen_for_other_instances(|| {
        let cursor = win::cursor_pos();
        let _ = slint::invoke_from_event_loop(move || with_state(|st| st.show_popup(None, cursor)));
    });

    // Premier lancement sans clé : on ouvre directement les paramètres.
    if !has_key && !background {
        let cursor = win::cursor_pos();
        state.show_popup(None, cursor);
    }

    slint::run_event_loop_until_quit()?;
    Ok(())
}
