//! Notification area icon and its menu.

use crate::app::with_state;
use crate::win;
use std::sync::Arc;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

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

    let tray = TrayIconBuilder::new()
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

    Ok(tray)
}
