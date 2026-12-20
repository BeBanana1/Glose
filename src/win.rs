//! Petits utilitaires Win32 : sélection, curseur, fenêtres, identifiants.

use std::ffi::c_void;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Security::Credentials::*;
use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn key_input(vk: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn is_down(vk: u16) -> bool {
    unsafe { GetAsyncKeyState(vk as i32) < 0 }
}

/// Copie la sélection de l'application au premier plan (Ctrl+C simulé)
/// et renvoie le texte. Si rien n'a été copié, renvoie le presse-papiers actuel.
/// Restaure l'ancien contenu texte du presse-papiers ensuite.
pub fn capture_selection() -> Option<String> {
    let mut clip = arboard::Clipboard::new().ok()?;
    let previous = clip.get_text().ok();
    let seq_before = unsafe { GetClipboardSequenceNumber() };

    let mut inputs: Vec<INPUT> = Vec::new();
    // Relâche les modificateurs encore enfoncés (sinon on enverrait Ctrl+Alt+C).
    let alt_or_win = [VK_LMENU, VK_RMENU, VK_LWIN, VK_RWIN]
        .iter()
        .any(|&k| is_down(k));
    if alt_or_win {
        // Touche « masque » pour éviter l'ouverture du menu (Alt) ou du menu Démarrer (Win).
        inputs.push(key_input(0xE8, false));
        inputs.push(key_input(0xE8, true));
    }
    for k in [
        VK_LMENU,
        VK_RMENU,
        VK_LSHIFT,
        VK_RSHIFT,
        VK_LWIN,
        VK_RWIN,
        VK_LCONTROL,
        VK_RCONTROL,
    ] {
        if is_down(k) {
            inputs.push(key_input(k, true));
        }
    }
    inputs.push(key_input(VK_CONTROL, false));
    inputs.push(key_input(u16::from(b'C'), false));
    inputs.push(key_input(u16::from(b'C'), true));
    inputs.push(key_input(VK_CONTROL, true));
    unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        );
    }

    // Attend que l'application ait rempli le presse-papiers (max ~350 ms).
    let start = Instant::now();
    let mut changed = false;
    while start.elapsed() < Duration::from_millis(350) {
        if unsafe { GetClipboardSequenceNumber() } != seq_before {
            changed = true;
            std::thread::sleep(Duration::from_millis(15));
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    if changed {
        let text = clip.get_text().ok();
        if let Some(prev) = previous {
            let _ = clip.set_text(prev);
        }
        text
    } else {
        previous
    }
}

pub fn cursor_pos() -> (i32, i32) {
    let mut p = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

/// Zone de travail (sans la barre des tâches) de l'écran contenant ce point.
pub fn work_area_at(x: i32, y: i32) -> RECT {
    unsafe {
        let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut info);
        info.rcWork
    }
}

fn set_dwm_i32(hwnd: HWND, attr: i32, value: i32) -> bool {
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            attr as u32,
            &value as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        ) == 0
    }
}

/// Vrai si Windows est en thème sombre pour les applications.
pub fn system_dark_mode() -> bool {
    unsafe {
        let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        let val = wide("AppsUseLightTheme");
        let mut data: u32 = 1;
        let mut size = std::mem::size_of::<u32>() as u32;
        let ok = RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut data as *mut u32 as *mut c_void,
            &mut size,
        ) == ERROR_SUCCESS;
        ok && data == 0
    }
}

/// Style de la fenêtre popup : coins arrondis Windows 11, absente de la barre des tâches,
/// et fond Acrylic (flou translucide) si `backdrop` est vrai. Renvoie vrai s'il a pu être activé.
pub fn style_popup(hwnd: isize, backdrop: bool) -> bool {
    use windows_sys::Win32::UI::Controls::MARGINS;
    let hwnd = hwnd as HWND;
    unsafe {
        set_dwm_i32(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(
            hwnd,
            GWL_EXSTYLE,
            (ex | WS_EX_TOOLWINDOW as isize) & !(WS_EX_APPWINDOW as isize),
        );
        // Sans ces styles, DWM ne dessine pas de boutons de légende (✕) par-dessus le contenu
        // une fois le cadre étendu à toute la fenêtre.
        let st = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let strip = (WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX) as isize;
        if st & strip != 0 {
            SetWindowLongPtrW(hwnd, GWL_STYLE, st & !strip);
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }

        if !backdrop {
            return false;
        }
        // Teinte sombre ou claire du fond, selon le thème de Windows.
        set_dwm_i32(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            system_dark_mode() as i32,
        );
        // Fond système disponible seulement à partir de Windows 11 22H2 : sinon l'appel échoue.
        if !set_dwm_i32(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_TRANSIENTWINDOW) {
            return false;
        }
        // Étend le cadre DWM sur toute la fenêtre : les pixels transparents
        // dessinés par Slint laissent alors voir le fond Acrylic.
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        DwmExtendFrameIntoClientArea(hwnd, &margins) == 0
    }
}

pub fn bring_to_front(hwnd: isize) {
    unsafe {
        SetForegroundWindow(hwnd as HWND);
    }
}

/// Vrai si la fenêtre au premier plan appartient à notre processus.
pub fn foreground_is_ours() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, &mut pid);
        pid == GetCurrentProcessId()
    }
}

/// Empêche deux instances de tourner en même temps.
pub fn single_instance() -> bool {
    unsafe {
        let name = wide("Local\\Glose-single-instance");
        let h = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
        !h.is_null() && GetLastError() != ERROR_ALREADY_EXISTS
    }
}

const CRED_TARGET: &str = "Glose/DeepL-API-Key";

pub fn cred_read() -> Option<String> {
    unsafe {
        let target = wide(CRED_TARGET);
        let mut pcred: *mut CREDENTIALW = std::ptr::null_mut();
        if CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut pcred) == 0 {
            return None;
        }
        let c = &*pcred;
        let bytes = std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize);
        let s = String::from_utf8(bytes.to_vec()).ok();
        CredFree(pcred as *const c_void);
        s
    }
}

pub fn cred_write(secret: &str) -> bool {
    unsafe {
        let mut target = wide(CRED_TARGET);
        let mut user = wide("deepl");
        let mut blob = secret.as_bytes().to_vec();
        let mut cred: CREDENTIALW = std::mem::zeroed();
        cred.Type = CRED_TYPE_GENERIC;
        cred.TargetName = target.as_mut_ptr();
        cred.UserName = user.as_mut_ptr();
        cred.CredentialBlobSize = blob.len() as u32;
        cred.CredentialBlob = blob.as_mut_ptr();
        cred.Persist = CRED_PERSIST_LOCAL_MACHINE;
        CredWriteW(&cred, 0) != 0
    }
}

// ---------------------------------------------------------------- instance unique

const SHOW_EVENT: &str = "Local\\Glose-show-popup";

/// Demande à l'instance déjà lancée d'afficher son popup.
pub fn signal_existing_instance() {
    unsafe {
        let name = wide(SHOW_EVENT);
        let h = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
        if !h.is_null() {
            SetEvent(h);
            CloseHandle(h);
        }
    }
}

/// Appelle `on_signal` (depuis un thread) chaque fois qu'une autre instance est lancée.
pub fn listen_for_other_instances(on_signal: impl Fn() + Send + 'static) {
    let name = wide(SHOW_EVENT);
    let h = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) } as usize;
    if h == 0 {
        return;
    }
    std::thread::spawn(move || {
        loop {
            let r = unsafe { WaitForSingleObject(h as HANDLE, INFINITE) };
            if r != WAIT_OBJECT_0 {
                break;
            }
            on_signal();
        }
    });
}

// ---------------------------------------------------------------- démarrage automatique

use windows_sys::Win32::System::Registry::*;

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "Glose";

fn autostart_command() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(format!("\"{}\" --background", exe.display()))
}

pub fn autostart_enabled() -> bool {
    unsafe {
        let key = wide(RUN_KEY);
        let val = wide(RUN_VALUE);
        let mut size = 0u32;
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        ) == ERROR_SUCCESS
    }
}

pub fn set_autostart(enabled: bool) {
    unsafe {
        let key = wide(RUN_KEY);
        let val = wide(RUN_VALUE);
        if enabled {
            let Some(cmd) = autostart_command() else {
                return;
            };
            let data = wide(&cmd);
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                val.as_ptr(),
                REG_SZ,
                data.as_ptr() as *const c_void,
                (data.len() * 2) as u32,
            );
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), val.as_ptr());
        }
    }
}
