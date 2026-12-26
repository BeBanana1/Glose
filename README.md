# Glose

A lightweight [DeepL](https://www.deepl.com/) client for Windows 11, written in Rust with [Slint](https://slint.dev/).

Glose sits quietly in the notification area. Select text anywhere, press a hotkey, and the translation appears in a small popup next to the cursor.

> Glose is not an official DeepL product. It uses the [DeepL API](https://developers.deepl.com/) with your own key.

## Features

- **Translate the selection** with a global hotkey (Ctrl+Alt+D by default, configurable).
- **Live translation** while you edit the source text.
- **Fallback language**: when the text is already in the target language, the target switches to another one set in the settings (for example FR → EN and EN → FR).
- **Source and target language** picked in the popup (the source can be detected automatically), with defaults set in the settings.
- **26 target languages**, a button to swap the direction and a button to copy the result.
- **Windows 11 look**: Fluent light and dark themes (following Windows, or set in the settings), rounded corners, translucent Acrylic backdrop.
- **Lightweight**: a few MB of private memory when idle, a pre-loaded popup that opens instantly, a reused HTTPS connection.
- **Proxy settings of Windows** used automatically.
- **Start with Windows** (optional, off by default).
- **API key stored safely** in Windows Credential Manager.

## Requirements

- Windows 11 (Windows 10 works too, without the translucent backdrop).
- A DeepL API key. The **DeepL API Free** plan (free, with a monthly character quota) is enough for personal use. It is separate from the consumer DeepL Pro subscription: create one at [deepl.com/pro-api](https://www.deepl.com/pro-api).

## Usage

1. Run `Glose.exe`. On first launch the settings open: paste your API key and click **Save** or press **Enter**.
2. Select text in any application, then press **Ctrl+Alt+D**.
3. The popup opens next to the cursor with the translation. You can edit the source text, change the source or target language, or copy the result. Each new opening starts from the default languages, on the translation view.
4. **Ctrl+Enter** copies the translation and closes the popup, ready to paste (a pinned popup stays open).
5. **Escape** or clicking elsewhere closes the popup. Once pinned, it stays open when you click elsewhere, and keeps its place when you translate something else.

If nothing is selected, the popup opens with the clipboard text, without sending it to DeepL: click **Translate** or press **Ctrl+Enter** to translate it, or type over it. Editing it also translates it. If the application was only slow to copy (up to 3 seconds), its selection then replaces that text and is translated. If the clipboard holds more than 256 MB, Glose could not put it back afterwards: it leaves it alone, and asks you to copy the text yourself. Texts over 5,000 characters wait for **Translate** too, so that a whole document selected by mistake does not use up your quota. In Windows Terminal, the console and Git Bash, Glose copies with Ctrl+Insert instead of Ctrl+C, so pressing the hotkey never stops a running command. Launching `Glose.exe` again while it is running simply shows the popup. Left-click the notification area icon to open it, right-click for the menu (settings, quit).

### Settings

- **DeepL API key**: free keys end with `:fx` and are detected automatically. Clear the field and save to remove the key.
- **Default languages**: the source (or *Detect language*) and target selected each time the popup opens.
- **Fallback language**: the target the popup switches to when the text is already in the target language. Text in the fallback language switches back to the default target.
- **Hotkey**: click it (or press Enter or Space on it), then press the new shortcut (Ctrl, Alt or Win + a letter, digit, Space or F1-F12). Escape cancels. Windows treats Ctrl+Alt as AltGr, so a Ctrl+Alt shortcut that types a character on your keyboard (Ctrl+Alt+E types € on many European layouts) is refused: it would block that character everywhere.
- **Theme**: *System* follows the Windows light or dark mode, even when it changes while Glose runs. *Light* and *Dark* keep one theme.
- **Start Glose with Windows** (off by default): Glose then starts hidden in the notification area.

### Where data is stored

| Data | Location |
|---|---|
| API key | Windows Credential Manager, entry `Glose/DeepL-API-Key` |
| Languages, hotkey and theme | `%APPDATA%\Glose\config.json` |
| Autostart | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, value `Glose` |

## Building

You need [Rust](https://rustup.rs/) (MSVC toolchain) and the Visual Studio C++ build tools.

```powershell
cargo build --release
```

The executable is written to `target\release\glose.exe`.

If the project path is very long, linking can fail with `LNK1104`. In that case, point `CARGO_TARGET_DIR` to a folder with a short path.

## Code layout

| File | Role |
|---|---|
| `ui/app.slint` | The UI: translation view and settings view |
| `src/main.rs` | Entry point: starts everything, handles the global hotkey |
| `src/app.rs` | Popup logic and UI callbacks |
| `src/worker.rs` | Network thread |
| `src/tray.rs` | Notification area icon and menu |
| `src/config.rs`, `src/hotkey.rs`, `src/languages.rs` | Settings file, hotkey labels, language list |
| `src/deepl.rs` | DeepL API client |
| `src/win/http.rs` | HTTPS client, on the one built into Windows |
| `src/win.rs` | Win32 helpers: selection capture, positioning, Acrylic backdrop, credentials, autostart |

Contribution rules (for humans and AI agents) are in [AGENTS.md](AGENTS.md).

## License

Glose's code is released under the [MIT license](LICENSE).

Glose uses [Slint](https://slint.dev/), which is distributed under its own license (GPLv3, royalty-free license or commercial license). If you distribute Glose, make sure your use complies with the Slint license you choose.
