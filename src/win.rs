//! Small Win32 helpers: selection, cursor, windows, credentials, autostart.

pub mod http;

use std::ffi::c_void;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Security::Credentials::*;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardOwner,
    GetClipboardSequenceNumber, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows_sys::Win32::System::Ole::{
    CF_BITMAP, CF_DSPBITMAP, CF_DSPENHMETAFILE, CF_DSPMETAFILEPICT, CF_ENHMETAFILE, CF_GDIOBJFIRST,
    CF_GDIOBJLAST, CF_METAFILEPICT, CF_OWNERDISPLAY, CF_PALETTE, CF_PRIVATEFIRST, CF_PRIVATELAST,
    CF_UNICODETEXT,
};
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Simulated key press or release, with the scan code and extended flag a real keyboard
/// sends. Some applications ignore keys without them.
fn key_input(vk: u16, up: bool) -> INPUT {
    let mut flags = if up { KEYEVENTF_KEYUP } else { 0 };
    // Without the flag, Insert reads as the numeric keypad's Ins, and the right-hand
    // modifiers as the left-hand ones.
    if matches!(vk, VK_INSERT | VK_RMENU | VK_RCONTROL | VK_LWIN | VK_RWIN) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    let scan = unsafe { MapVirtualKeyW(vk.into(), MAPVK_VK_TO_VSC) };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: u16::try_from(scan).unwrap_or(0),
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

/// Modifier keys held down.
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

/// Keys of a hotkey being recorded.
pub struct PressedHotkey {
    pub modifiers: Modifiers,
    /// "D", "1", "F5" or "Space", as the hotkey registration understands it.
    pub key: String,
    /// Character that Ctrl+Alt with this key types on the current keyboard layout, as
    /// Windows treats Ctrl+Alt as AltGr. A hotkey on it would block typing that character.
    pub altgr_char: Option<char>,
}

/// State of a key in the message being handled, so call it from a key event of the
/// UI thread. AltGr counts as Ctrl+Alt, as Windows treats it.
fn key_down(vk: u16) -> bool {
    unsafe { GetKeyState(i32::from(vk)) < 0 }
}

/// Modifiers held in the key event being handled (see `key_down`).
pub fn pressed_modifiers() -> Modifiers {
    Modifiers {
        ctrl: key_down(VK_CONTROL),
        alt: key_down(VK_MENU),
        shift: key_down(VK_SHIFT),
        win: key_down(VK_LWIN) || key_down(VK_RWIN),
    }
}

/// Reads the hotkey being typed from the physical keys, so it does not depend on what they
/// type: on Swiss or AZERTY keyboards Ctrl+Alt+E types "€" and the digit keys type "&",
/// "é"... Call it from a key event (see `key_down`). None if the key is not a letter,
/// digit, F1-F12 or Space.
pub fn pressed_hotkey() -> Option<PressedHotkey> {
    let down = key_down;
    let vk = (u16::from(b'A')..=u16::from(b'Z'))
        .chain(u16::from(b'0')..=u16::from(b'9'))
        .chain(VK_F1..=VK_F12)
        .chain([VK_SPACE])
        .find(|&vk| down(vk))?;
    let key = match vk {
        VK_SPACE => "Space".to_string(),
        VK_F1..=VK_F12 => format!("F{}", vk - VK_F1 + 1),
        _ => char::from_u32(vk.into())?.to_string(),
    };
    let modifiers = pressed_modifiers();
    let altgr_char = if modifiers.ctrl && modifiers.alt && !modifiers.win {
        altgr_char(vk, modifiers.shift)
    } else {
        None
    };
    Some(PressedHotkey {
        modifiers,
        key,
        altgr_char,
    })
}

/// Character typed by `vk` with Ctrl+Alt (and Shift if `shift`) on the keyboard layout
/// of this thread, if any.
fn altgr_char(vk: u16, shift: bool) -> Option<char> {
    let mut state = [0u8; 256];
    for k in [VK_CONTROL, VK_MENU, vk] {
        state[usize::from(k)] = 0x80;
    }
    if shift {
        state[usize::from(VK_SHIFT)] = 0x80;
    }
    let mut buf = [0u16; 8];
    // Flag 4: leave the keyboard state, such as a pending dead key, unchanged.
    let n = unsafe {
        let layout = GetKeyboardLayout(0);
        let scan = MapVirtualKeyExW(vk.into(), MAPVK_VK_TO_VSC, layout);
        ToUnicodeEx(
            vk.into(),
            scan,
            state.as_ptr(),
            buf.as_mut_ptr(),
            buf.len() as i32,
            4,
            layout,
        )
    };
    // A negative count is a dead key, which types a character too.
    if n == 0 {
        return None;
    }
    char::decode_utf16(buf)
        .next()?
        .ok()
        .filter(|c| !c.is_control())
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

// ---------------------------------------------------------------- clipboard

/// Open clipboard, closed when dropped.
struct ClipboardLock;

impl ClipboardLock {
    /// Opens the clipboard, retrying for a moment if another application holds it.
    fn open() -> Option<Self> {
        for _ in 0..10 {
            if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                return Some(Self);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    }
}

impl Drop for ClipboardLock {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

/// True if the data of a clipboard format is a block of global memory, which can be
/// copied byte for byte. GDI objects (bitmaps, metafiles, palettes) and private formats
/// hold other kinds of handles; Windows synthesizes CF_BITMAP from a saved CF_DIB.
fn is_memory_format(format: u32) -> bool {
    let Ok(f) = u16::try_from(format) else {
        return false;
    };
    !matches!(
        f,
        CF_BITMAP
            | CF_METAFILEPICT
            | CF_PALETTE
            | CF_ENHMETAFILE
            | CF_OWNERDISPLAY
            | CF_DSPBITMAP
            | CF_DSPMETAFILEPICT
            | CF_DSPENHMETAFILE
    ) && !(CF_PRIVATEFIRST..=CF_PRIVATELAST).contains(&f)
        && !(CF_GDIOBJFIRST..=CF_GDIOBJLAST).contains(&f)
}

/// The data on the clipboard is longer than allowed.
#[derive(Debug, PartialEq)]
struct TooLarge;

/// Copy of the data of a clipboard format, if it is stored in global memory. Nothing is copied
/// if it is longer than `max` bytes. Needs a `ClipboardLock`.
fn clipboard_data(
    _lock: &ClipboardLock,
    format: u32,
    max: usize,
) -> Result<Option<Vec<u8>>, TooLarge> {
    if !is_memory_format(format) {
        return Ok(None);
    }
    unsafe {
        let h = GetClipboardData(format);
        if h.is_null() {
            return Ok(None);
        }
        let size = GlobalSize(h);
        if size > max {
            return Err(TooLarge);
        }
        let p = GlobalLock(h).cast::<u8>();
        if p.is_null() {
            return Ok(None);
        }
        let data = std::slice::from_raw_parts(p, size).to_vec();
        GlobalUnlock(h);
        Ok(Some(data))
    }
}

/// Puts a copy of `data` on the clipboard in `format`. Needs a `ClipboardLock`.
/// Returns true if it worked.
fn set_clipboard_data(_lock: &ClipboardLock, format: u32, data: &[u8]) -> bool {
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, data.len().max(1));
        if h.is_null() {
            return false;
        }
        let p = GlobalLock(h).cast::<u8>();
        if p.is_null() {
            GlobalFree(h);
            return false;
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
        GlobalUnlock(h);
        // On success the system owns the memory.
        let ok = !SetClipboardData(format, h).is_null();
        if !ok {
            GlobalFree(h);
        }
        ok
    }
}

/// Text of CF_UNICODETEXT data: UTF-16 up to a null character.
fn decode_text(data: &[u8]) -> String {
    let units: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_ne_bytes(c))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// Text on the clipboard, if it holds any.
fn read_text(lock: &ClipboardLock) -> Option<String> {
    let data = clipboard_data(lock, u32::from(CF_UNICODETEXT), usize::MAX);
    data.ok()?.map(|data| decode_text(&data))
}

fn clipboard_text() -> Option<String> {
    read_text(&ClipboardLock::open()?)
}

/// Replaces the clipboard contents with `text`. Returns true if it worked.
pub fn set_clipboard_text(text: &str) -> bool {
    let Some(lock) = ClipboardLock::open() else {
        return false;
    };
    let data: Vec<u8> = wide(text).into_iter().flat_map(u16::to_ne_bytes).collect();
    unsafe { EmptyClipboard() };
    set_clipboard_data(&lock, u32::from(CF_UNICODETEXT), &data)
}

/// Saved clipboard contents: every format stored in global memory, with its data
/// (text, rich text, HTML, images, file lists...).
type ClipboardContents = Vec<(u32, Vec<u8>)>;

/// Largest clipboard contents saved, all formats together. A screenshot of three 4K monitors
/// fits: 100 MB, twice as Windows offers it in two formats.
const MAX_SAVED_CLIPBOARD: usize = 256 * 1024 * 1024;

/// Saves all the clipboard contents, or none if they are over `MAX_SAVED_CLIPBOARD`: putting
/// back a part of them would lose the rest. The other formats are then not even asked for,
/// as the application may have to prepare them.
fn save_clipboard(lock: &ClipboardLock) -> Result<ClipboardContents, TooLarge> {
    let mut saved = Vec::new();
    let mut left = MAX_SAVED_CLIPBOARD;
    let mut format = 0;
    loop {
        format = unsafe { EnumClipboardFormats(format) };
        if format == 0 {
            return Ok(saved);
        }
        if let Some(data) = clipboard_data(lock, format, left)? {
            left -= data.len();
            saved.push((format, data));
        }
    }
}

/// Puts saved contents back on the clipboard, keeping them out of the clipboard
/// history (Win+V) and cloud sync, which already have them from when they were copied.
fn restore_clipboard(lock: &ClipboardLock, saved: &ClipboardContents) {
    unsafe { EmptyClipboard() };
    if saved.is_empty() {
        return;
    }
    for (format, data) in saved {
        set_clipboard_data(lock, *format, data);
    }
    for name in ["CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"] {
        let format = unsafe { RegisterClipboardFormatW(wide(name).as_ptr()) };
        if format != 0 {
            set_clipboard_data(lock, format, &0u32.to_ne_bytes());
        }
    }
}

/// Reads the text just copied and puts the saved contents back, without letting go of the
/// clipboard in between.
fn take_copy(lock: &ClipboardLock, saved: &ClipboardContents) -> Option<String> {
    let text = read_text(lock);
    restore_clipboard(lock, saved);
    text
}

fn clipboard_sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

/// Process of a window, or 0 if there is none.
fn window_process(hwnd: HWND) -> u32 {
    let mut pid = 0;
    if !hwnd.is_null() {
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    }
    pid
}

/// Processes of the foreground window and of the window with the keyboard focus, 0 if there
/// is none. They can differ: a system process hosts the windows of some Store apps.
fn front_processes() -> [u32; 2] {
    unsafe {
        let mut info: GUITHREADINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        GetGUIThreadInfo(0, &mut info);
        [
            window_process(GetForegroundWindow()),
            window_process(info.hwndFocus),
        ]
    }
}

/// How long the popup waits for the application to copy its selection.
const COPY_WAIT: Duration = Duration::from_millis(350);
/// How long a slower application can still deliver it, once the popup is open.
const LATE_COPY_WAIT: Duration = Duration::from_secs(3);
/// Before that, a copy cannot be the user's own: it takes longer to do by hand.
const MANUAL_COPY_MIN: Duration = Duration::from_secs(1);

/// Copy requested from an application that has not answered yet.
pub struct PendingCopy {
    saved: ClipboardContents,
    /// Clipboard sequence number before the request.
    sequence: u32,
    /// `front_processes` of the application.
    source: [u32; 2],
    requested: Instant,
}

impl PendingCopy {
    fn is_source(&self, pid: u32) -> bool {
        pid != 0 && self.source.contains(&pid)
    }

    /// Waits for the application to copy. Returns false after `LATE_COPY_WAIT`, once
    /// `cancelled` returns true, or as soon as the user may have copied something
    /// themselves: then the clipboard is theirs, and must be left alone.
    pub fn arrived(&self, cancelled: impl Fn() -> bool) -> bool {
        let mut popup_seen = false;
        while self.requested.elapsed() < LATE_COPY_WAIT && !cancelled() {
            let front = front_processes();
            if front.contains(&std::process::id()) {
                popup_seen = true;
            } else if front.iter().any(|&pid| self.is_source(pid))
                && (popup_seen || self.requested.elapsed() > MANUAL_COPY_MIN)
            {
                return false; // the user is back in the application
            }
            if clipboard_sequence() != self.sequence {
                return self.is_source(window_process(unsafe { GetClipboardOwner() }));
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        false
    }

    /// Returns the text of a copy that has `arrived`, if it has any, and restores the
    /// previous clipboard contents.
    pub fn take(self) -> Option<String> {
        // The application may keep the clipboard open while it prepares a large copy.
        let start = Instant::now();
        while start.elapsed() < LATE_COPY_WAIT {
            if let Some(lock) = ClipboardLock::open() {
                // Something else may have been copied in the meantime.
                if !self.is_source(window_process(unsafe { GetClipboardOwner() })) {
                    return None;
                }
                return take_copy(&lock, &self.saved);
            }
        }
        None
    }
}

/// Text found by `capture_selection`.
pub enum Captured {
    /// Just copied from the foreground application: the user's selection.
    Selection(String),
    /// Nothing was copied, so this is what the clipboard already held. The user did not
    /// pick it, and it may be private, such as a password.
    Clipboard(String),
    /// Nothing was asked from the application: the clipboard holds too much to be saved, and
    /// copying the selection would have lost it.
    ClipboardTooLarge,
}

/// Copies the selection of the foreground application (simulated Ctrl+C, or Ctrl+Insert
/// in terminals) and returns its text. The previous clipboard contents are restored
/// afterwards. If nothing was copied in time, returns the current clipboard text, and the
/// copy that may still come.
pub fn capture_selection() -> (Option<Captured>, Option<PendingCopy>) {
    // Without a copy of the clipboard it could not be restored: leave it as it is.
    let saved = match ClipboardLock::open().map(|lock| save_clipboard(&lock)) {
        Some(Ok(saved)) => saved,
        Some(Err(TooLarge)) => return (Some(Captured::ClipboardTooLarge), None),
        None => return (clipboard_text().map(Captured::Clipboard), None),
    };
    let sequence = clipboard_sequence();
    let source = front_processes();

    let copy_key = if foreground_is_terminal() {
        VK_INSERT
    } else {
        u16::from(b'C')
    };
    // Press Ctrl first, then release the other modifiers still held by the hotkey
    // (otherwise we would send Ctrl+Alt+C). Ctrl pressed in between keeps the released
    // Alt from opening the menu bar, and Win the Start menu. A non-modifier "mask" key
    // would do the same, but any such key ends the selection of a console window.
    let mut inputs = vec![key_input(VK_CONTROL, false)];
    for k in [VK_LMENU, VK_RMENU, VK_LSHIFT, VK_RSHIFT, VK_LWIN, VK_RWIN] {
        if is_down(k) {
            inputs.push(key_input(k, true));
        }
    }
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

    let requested = Instant::now();
    while requested.elapsed() < COPY_WAIT {
        if clipboard_sequence() != sequence {
            std::thread::sleep(Duration::from_millis(15));
            // Not available while the application is still writing to it.
            if let Some(lock) = ClipboardLock::open() {
                return (take_copy(&lock, &saved).map(Captured::Selection), None);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    let pending = PendingCopy {
        saved,
        sequence,
        source,
        requested,
    };
    (clipboard_text().map(Captured::Clipboard), Some(pending))
}

/// Size of the icons in the notification area, in pixels.
pub fn small_icon_size() -> u32 {
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) };
    u32::try_from(size).ok().filter(|&s| s > 0).unwrap_or(16)
}

pub fn cursor_pos() -> (i32, i32) {
    let mut p = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

/// Work area of a monitor (without the taskbar), in physical pixels.
pub struct Monitor {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    /// Physical pixels per logical pixel: 1.5 at 150%.
    pub scale: f32,
}

/// Monitor containing this point, or the nearest one. None if Windows cannot describe it,
/// for example because it was just unplugged.
pub fn monitor_at(x: i32, y: i32) -> Option<Monitor> {
    unsafe {
        let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut info) == 0 {
            return None;
        }
        let (mut dpi, mut dpi_y) = (0, 0);
        if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y) != 0 {
            return None;
        }
        Some(Monitor {
            left: info.rcWork.left,
            top: info.rcWork.top,
            right: info.rcWork.right,
            bottom: info.rcWork.bottom,
            scale: dpi as f32 / USER_DEFAULT_SCREEN_DPI as f32,
        })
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

/// Dark or light tint for the popup's Acrylic backdrop. It should match the UI theme.
pub fn set_dark_backdrop(hwnd: isize, dark: bool) {
    set_dwm_i32(hwnd as HWND, DWMWA_USE_IMMERSIVE_DARK_MODE, dark as i32);
}

static ON_SETTING_CHANGE: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();

/// Calls `f` on the UI thread each time a Windows setting changes (WM_SETTINGCHANGE),
/// once the popup has been styled with `style_popup`. The light or dark theme is one of
/// these settings, and winit resets the window's dark mode on any of them.
pub fn on_setting_change(f: fn()) {
    let _ = ON_SETTING_CHANGE.set(f);
}

static ON_DEACTIVATE: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();

/// Calls `f` on the UI thread each time another application takes the place of Glose in the
/// foreground, once the popup has been styled with `style_popup`.
pub fn on_deactivate(f: fn()) {
    let _ = ON_DEACTIVATE.set(f);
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
            WM_STYLECHANGING if lparam != 0 => {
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
            WM_SETTINGCHANGE => {
                if let Some(f) = ON_SETTING_CHANGE.get() {
                    f();
                }
            }
            WM_ACTIVATEAPP if wparam == 0 => {
                if let Some(f) = ON_DEACTIVATE.get() {
                    f();
                }
            }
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
/// The backdrop's tint is set apart, with `set_dark_backdrop`.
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
    window_process(unsafe { GetForegroundWindow() }) == std::process::id()
}

/// Prevents two instances from running at the same time: returns false if there is already one.
pub fn single_instance() -> bool {
    let name = wide("Local\\Glose-single-instance");
    let (created, error) = unsafe {
        let h = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
        (!h.is_null(), GetLastError())
    };
    is_first_instance(created, error)
}

/// Reads the outcome of `CreateMutexW`. Without a mutex there is no way to tell, so Glose
/// starts anyway, unless access to it is denied: it then belongs to an instance running as
/// administrator.
fn is_first_instance(created: bool, error: WIN32_ERROR) -> bool {
    if created {
        error != ERROR_ALREADY_EXISTS
    } else {
        error != ERROR_ACCESS_DENIED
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
        // An empty secret may come with a null pointer, which a slice must never hold.
        let s = if c.CredentialBlob.is_null() {
            None
        } else {
            let bytes = std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize);
            String::from_utf8(bytes.to_vec()).ok()
        };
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

/// Removes the secret. Returns true if there is none left.
pub fn cred_delete() -> bool {
    let target = wide(CRED_TARGET);
    unsafe {
        CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) != 0 || GetLastError() == ERROR_NOT_FOUND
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
            // This process was just launched by the user, so it may bring a window to the
            // front. Pass that right on, or the popup would open without the focus.
            AllowSetForegroundWindow(ASFW_ANY);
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

/// Adds or removes the autostart entry. Returns true if it is now as asked.
pub fn set_autostart(enabled: bool) -> bool {
    let key = wide(RUN_KEY);
    let val = wide(RUN_VALUE);
    if enabled {
        let Some(cmd) = autostart_command() else {
            return false;
        };
        let data = wide(&cmd);
        let error = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                val.as_ptr(),
                REG_SZ,
                data.as_ptr() as *const c_void,
                (data.len() * 2) as u32,
            )
        };
        error == ERROR_SUCCESS
    } else {
        let error = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), val.as_ptr()) };
        // There may be nothing to remove.
        matches!(error, ERROR_SUCCESS | ERROR_FILE_NOT_FOUND)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Ole::{CF_DIB, CF_DIBV5, CF_HDROP, CF_TEXT};

    #[test]
    fn a_second_instance_is_recognized() {
        assert!(is_first_instance(true, ERROR_SUCCESS));
        assert!(!is_first_instance(true, ERROR_ALREADY_EXISTS));
        assert!(!is_first_instance(false, ERROR_ACCESS_DENIED));
    }

    #[test]
    fn only_formats_in_global_memory_are_saved() {
        for format in [CF_UNICODETEXT, CF_TEXT, CF_DIB, CF_DIBV5, CF_HDROP] {
            assert!(is_memory_format(format.into()), "{format} is not saved");
        }
        // Formats registered by applications, such as "HTML Format".
        assert!(is_memory_format(0xC000));
        assert!(is_memory_format(0xFFFF));

        // GDI objects, and formats private to a window.
        for format in [
            CF_BITMAP,
            CF_METAFILEPICT,
            CF_PALETTE,
            CF_ENHMETAFILE,
            CF_OWNERDISPLAY,
            CF_PRIVATEFIRST,
            CF_PRIVATELAST,
            CF_GDIOBJFIRST,
            CF_GDIOBJLAST,
        ] {
            assert!(!is_memory_format(format.into()), "{format} is saved");
        }
        assert!(!is_memory_format(0x1_0000 + u32::from(CF_UNICODETEXT)));
    }

    #[test]
    fn clipboard_text_stops_at_the_null_character() {
        let data =
            |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_ne_bytes).collect() };
        assert_eq!(decode_text(&data("é€😀\0leftover")), "é€😀");
        assert_eq!(decode_text(&data("no null")), "no null");
        assert_eq!(decode_text(&[]), "");
        // A last byte alone is not a character.
        let mut odd = data("odd");
        odd.push(b'!');
        assert_eq!(decode_text(&odd), "odd");
    }

    #[test]
    fn the_popup_has_no_caption_nor_buttons() {
        let kept = WS_POPUP | WS_VISIBLE | WS_CLIPSIBLINGS;
        let style = kept | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;
        assert_eq!(filter_style(style), kept);
        assert_eq!(filter_style(kept), kept);
    }

    #[test]
    fn the_popup_is_not_in_the_taskbar() {
        let ex = filter_ex_style(WS_EX_APPWINDOW | WS_EX_TOPMOST);
        assert_eq!(ex, WS_EX_TOOLWINDOW | WS_EX_TOPMOST);
        assert_eq!(filter_ex_style(ex), ex);
    }

    #[test]
    fn glose_starts_when_the_mutex_cannot_be_created() {
        assert!(is_first_instance(false, ERROR_NOT_ENOUGH_MEMORY));
        assert!(is_first_instance(false, ERROR_INVALID_HANDLE));
    }
}
