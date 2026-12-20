//! Small Win32 helpers: selection, cursor, windows, credentials, autostart.

use std::ffi::c_void;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Security::Credentials::*;
use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn key_input(vk: u16, up: bool) -> INPUT {
    let mut flags = if up { KEYEVENTF_KEYUP } else { 0 };
    // Insert is an extended key: without the flag it reads as the numeric keypad's Ins.
    if vk == VK_INSERT {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn is_down(vk: u16) -> bool {
    unsafe { GetAsyncKeyState(vk as i32) < 0 }
}

/// Window classes of terminals where Ctrl+C stops the running program when nothing
/// is selected: Windows Terminal, the classic console and mintty (Git Bash, MSYS2).
/// They all copy the selection with Ctrl+Insert, which never sends an interrupt.
const TERMINAL_CLASSES: &[&str] = &[
    "CASCADIA_HOSTING_WINDOW_CLASS",
    "ConsoleWindowClass",
    "mintty",
];

/// True if the foreground window is one of `TERMINAL_CLASSES`.
fn foreground_is_terminal() -> bool {
    let mut buf = [0u16; 64];
    let len = unsafe { GetClassNameW(GetForegroundWindow(), buf.as_mut_ptr(), buf.len() as i32) };
    let class = String::from_utf16_lossy(&buf[..usize::try_from(len).unwrap_or(0)]);
    TERMINAL_CLASSES.contains(&class.as_str())
}

/// Copies the selection of the foreground application (simulated Ctrl+C, or Ctrl+Insert
/// in terminals) and returns its text. If nothing was copied, returns the current
/// clipboard text. The previous clipboard text is restored afterwards.
pub fn capture_selection() -> Option<String> {
    let mut clip = arboard::Clipboard::new().ok()?;
    let previous = clip.get_text().ok();
    let seq_before = unsafe { GetClipboardSequenceNumber() };

    let mut inputs: Vec<INPUT> = Vec::new();
    // Release modifiers that are still held (otherwise we would send Ctrl+Alt+C).
    let alt_or_win = [VK_LMENU, VK_RMENU, VK_LWIN, VK_RWIN]
        .iter()
        .any(|&k| is_down(k));
    if alt_or_win {
        // "Mask" key so releasing Alt does not open the menu bar, or Win the Start menu.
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
    let copy_key = if foreground_is_terminal() {
        VK_INSERT
    } else {
        u16::from(b'C')
    };
    inputs.push(key_input(VK_CONTROL, false));
    inputs.push(key_input(copy_key, false));
    inputs.push(key_input(copy_key, true));
    inputs.push(key_input(VK_CONTROL, true));
    unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        );
    }

    // Wait for the application to fill the clipboard (~350 ms max).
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

/// Work area (excluding the taskbar) of the monitor containing this point.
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

/// True if Windows uses the dark theme for applications.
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

const POPUP_SUBCLASS_ID: usize = 0x676C6F73; // "glos"

/// No caption, system menu or caption buttons on the popup.
fn filter_style(style: u32) -> u32 {
    style & !(WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX)
}

/// Tool window: hidden from the taskbar and from Alt+Tab.
fn filter_ex_style(ex: u32) -> u32 {
    (ex | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW
}

unsafe extern "system" fn popup_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    unsafe {
        match msg {
            WM_STYLECHANGING => {
                let change = &mut *(lparam as *mut STYLESTRUCT);
                if wparam as i32 == GWL_STYLE {
                    change.styleNew = filter_style(change.styleNew);
                } else if wparam as i32 == GWL_EXSTYLE {
                    change.styleNew = filter_ex_style(change.styleNew);
                }
            }
            // The popup has no non-client area, but DefWindowProc still paints a title bar
            // straight into the window on activation. Slint only repaints the regions it
            // changed, so that title bar would stay on top of the content.
            // lParam = -1 keeps the activation logic and skips the non-client repaint.
            WM_NCACTIVATE => return DefSubclassProc(hwnd, msg, wparam, -1),
            WM_NCPAINT => return 0,
            WM_NCDESTROY => {
                RemoveWindowSubclass(hwnd, Some(popup_subclass), POPUP_SUBCLASS_ID);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }
}

/// Styles the popup window: Windows 11 rounded corners, hidden from the taskbar,
/// and an Acrylic (blurred, translucent) backdrop if `backdrop` is true.
/// Returns true if the backdrop could be enabled.
pub fn style_popup(hwnd: isize, backdrop: bool) -> bool {
    use windows_sys::Win32::UI::Controls::MARGINS;
    let hwnd = hwnd as HWND;
    unsafe {
        set_dwm_i32(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);

        // winit gives frameless windows a caption and a system menu, and re-applies its
        // styles every time the window is shown or hidden. With the DWM frame extended
        // over the whole window, Windows would then draw a title bar and caption buttons
        // on top of the content. A subclass filters those styles out on every change.
        SetWindowSubclass(hwnd, Some(popup_subclass), POPUP_SUBCLASS_ID, 0);
        let st = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if st != filter_style(st) || ex != filter_ex_style(ex) {
            SetWindowLongW(hwnd, GWL_STYLE, filter_style(st) as i32);
            SetWindowLongW(hwnd, GWL_EXSTYLE, filter_ex_style(ex) as i32);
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
        // Dark or light backdrop tint, following the Windows theme.
        set_dwm_i32(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            system_dark_mode() as i32,
        );
        // System backdrops exist only from Windows 11 22H2: on older systems this call fails.
        if !set_dwm_i32(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_TRANSIENTWINDOW) {
            return false;
        }
        // Extend the DWM frame to the whole window: transparent pixels
        // drawn by Slint then show the Acrylic backdrop.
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

/// True if the foreground window belongs to this process.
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

/// Prevents two instances from running at the same time.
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

// ---------------------------------------------------------------- single instance

const SHOW_EVENT: &str = "Local\\Glose-show-popup";

/// Asks the already running instance to show its popup.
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

/// Calls `on_signal` (from a background thread) each time another instance is launched.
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

// ---------------------------------------------------------------- autostart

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
