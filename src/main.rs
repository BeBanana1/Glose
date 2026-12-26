// The test runner needs a console to print its results.
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod app;
mod config;
mod deepl;
mod hotkey;
mod languages;
mod tray;
mod win;
mod worker;

use app::{State, connect_callbacks, hwnd, translate_selection, with_state};
use config::{config_path, load_config, save_config};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use hotkey::DEFAULT_HOTKEY;
use languages::{LANGS, source_model};
use slint::{ComponentHandle, ModelRc, PhysicalPosition, SharedString, VecModel};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::mpsc::channel;
use tray_icon::menu::MenuItem;
use worker::{Job, worker};

slint::include_modules!();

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
        let _ = win::set_autostart(true); // not worth an error message at startup
    }
    // Create the config file on the first launch, so that the next one is not a first run.
    // An existing file is never rewritten here.
    if config_path().is_some_and(|p| !p.exists()) {
        let _ = save_config(&config);
    }

    let hk_label = config.hotkey.clone();
    let state = State::new(
        &app,
        tx,
        latest,
        config,
        has_key,
        hotkeys,
        open_item.clone(),
    );
    state.set_detected(None);
    state.reset_languages();
    state.sync_settings();
    state.apply_theme();
    // Deferred, so that it runs after winit's own handling of the change.
    win::on_setting_change(|| {
        let _ = slint::invoke_from_event_loop(|| with_state(|st| st.apply_theme()));
    });
    // Deferred, so that the other application is in the foreground by then.
    win::on_deactivate(|| {
        let _ = slint::invoke_from_event_loop(|| with_state(|st| st.close_if_left()));
    });
    // If the saved hotkey is taken, fall back to the default one for this session only:
    // the saved one may be free again at the next start.
    if state.register_hotkey(&hk_label).is_err() {
        let error = if hk_label != DEFAULT_HOTKEY && state.register_hotkey(DEFAULT_HOTKEY).is_ok() {
            format!("{hk_label} is taken: using {DEFAULT_HOTKEY}")
        } else {
            "Hotkey unavailable: pick another one".to_string()
        };
        app.set_hotkey_error(error.into());
    }
    connect_callbacks(&state);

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

    let _tray = tray::create(&open_item)?;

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
