//! Notification area icon and its menu.

use crate::app::with_state;
use crate::win;
use std::sync::Arc;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// Shows the icon, until the returned value is dropped. `open_item` is the first menu item.
pub fn create(open_item: &MenuItem) -> Result<TrayIcon, Box<dyn std::error::Error>> {
    let menu = Menu::new();
    let settings_item = MenuItem::new("Settings", true, None);
    let quit_item = MenuItem::new("Quit", true, None);
    menu.append_items(&[
        open_item,
        &settings_item,
        &PredefinedMenuItem::separator(),
        &quit_item,
    ])?;
    let (open_id, settings_id, quit_id) = (
        open_item.id().clone(),
        settings_item.id().clone(),
        quit_item.id().clone(),
    );

    // The icon of the executable, set by `build.rs`.
    let size = win::small_icon_size();
    let icon = Icon::from_resource(1, Some((size, size)))?;
    let tray = TrayIconBuilder::new()
        .with_icon(icon)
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

    Ok(tray)
}
