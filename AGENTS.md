# AGENTS.md

Rules for anyone (human or AI agent) working on this repository. Read this file before making changes.

## Project

Glose is a lightweight DeepL client for Windows 11, written in Rust with the [Slint](https://slint.dev/) UI toolkit. It lives in the notification area; a global hotkey copies the current selection and shows its translation in a small popup next to the cursor.

Goals, in order of priority:

1. **Fast and light.** Instant popup, a few MB of private memory when idle, no background work when hidden.
2. **Native Windows 11 feel.** Fluent style, rounded corners, Acrylic backdrop, light and dark themes.
3. **Simple.** One window, one job. Features that turn Glose into a full translation suite are out of scope.

## Language

**Everything in this repository is written in English**, with no exceptions:

- code: identifiers, comments, doc comments, log and error messages;
- user interface strings;
- documentation: README, this file, any other Markdown;
- commit messages, branch names, issues and pull requests.

The first commit message predates this rule and is in French; published history is not rewritten for it.

## Repository layout

| Path | Purpose |
|---|---|
| `ui/app.slint` | The whole UI: translation view and settings view |
| `src/main.rs` | Entry point: creates everything, handles the global hotkey, runs the event loop |
| `src/app.rs` | App state, popup logic, selection capture flow, UI callbacks |
| `src/worker.rs` | Network worker thread: jobs, fallback language |
| `src/tray.rs` | Notification area icon and its menu |
| `src/config.rs` | Config file |
| `src/hotkey.rs` | Hotkey labels and parsing |
| `src/languages.rs` | Language list and combo box positions |
| `src/deepl.rs` | DeepL API client |
| `src/win.rs` | Win32 helpers: selection capture, cursor and monitor geometry, window styling and backdrop, Credential Manager, autostart, single instance |
| `src/win/http.rs` | Blocking HTTPS client on WinHTTP (Windows certificates and proxy settings, reused connection) |
| `.github/workflows/ci.yml` | Checks run by GitHub Actions |
| `assets/glose.ico` | Icon of the executable and of the notification area |
| `build.rs` | Compiles the Slint UI with the `fluent` style, and adds the icon and version to the executable |
| `dist/` | Local copy of the release executable (git-ignored) |

## Build and checks

Requirements: Windows, Rust stable with the MSVC toolchain, Visual Studio C++ build tools.

```powershell
cargo build --release
```

Before every commit, all of these must pass with no warnings:

```powershell
cargo fmt --check
cargo clippy --release --all-targets --locked -- -D warnings
cargo test --release --locked
cargo build --release --locked
```

GitHub Actions runs the same commands on every push and pull request (`.github/workflows/ci.yml`): keep both lists identical. `--locked` refuses an outdated `Cargo.lock`: after a change in `Cargo.toml`, run `cargo build --release` once without it, and commit both files.

If linking fails with `LNK1104`, the project path is too long for MSVC: set `CARGO_TARGET_DIR` to a short path.

## Architecture rules

- **Never block the UI thread.** Network calls run on the worker thread in `worker.rs` and communicate through the `Job` channel. Results come back with `upgrade_in_event_loop` / `invoke_from_event_loop`. Selection capture (`win::capture_selection`) runs on its own short-lived thread.
- **Ignore stale results.** Each translation request carries a sequence number; results whose number is not the latest are dropped. Keep this when changing the flow.
- **Slint objects stay on the main thread.** Background threads only hold `slint::Weak` handles or send closures to the event loop.
- **Keep `unsafe` in `src/win.rs` and its submodules (`src/win/`).** Use `windows-sys`, keep each `unsafe` block as small as possible, and wrap it in a safe function with a clear contract. No raw Win32 calls anywhere else.
- **The popup is pre-created and reused.** It is shown and hidden, never destroyed. Do not add work to the show path that is not needed to display it.

## Performance budget

- Idle **private memory** must stay under 15 MB (about 7 MB today). Measure it before and after any change that adds a dependency, a renderer feature or a background task, with Task Manager's "Memory" column or `(Get-Process Glose).PrivateMemorySize64`. The working set shown by `tasklist` (about 50 MB) is mostly shared system libraries and is not the budget.
- Use Slint's **software renderer**. The OpenGL/Skia renderers load GPU drivers and cost 100+ MB.
- No webviews, no async runtime (`tokio`), no new background threads or timers that run while the popup is hidden.
- Every new dependency must be justified. Prefer the standard library, `windows-sys` or a few lines of code over a crate. Disable default features you do not need.

## Security and privacy

- The DeepL API key is stored **only** in Windows Credential Manager (target `Glose/DeepL-API-Key`). Never write it to the config file, logs, error messages, the clipboard or the repository.
- The only network destination is the DeepL API (`api.deepl.com` or `api-free.deepl.com`). No telemetry, analytics, update checks or other remote calls.
- Text captured from the user's selection is sent to DeepL for translation and nowhere else. Do not log it or persist it.
- Clipboard text shown because nothing was selected may be private (a password, for example). Never send it before the user asks for it or edits it.
- A copy that comes late, after the popup opened, is only taken when it is surely the one Glose asked for (`PendingCopy` in `src/win.rs`). When in doubt, leave the clipboard alone: it may hold something the user just copied.
- When capturing the selection, restore the user's previous clipboard contents afterwards (all formats, not only text). If they are too large to be saved (`MAX_SAVED_CLIPBOARD` in `src/win.rs`), do not capture the selection at all.
- The API key is only in the UI while the settings are on screen. Clear it when they close or the popup hides.
- Never commit secrets, API keys, tokens or personal data, including in tests, examples and screenshots.

## Compatibility

- **Config file** (`%APPDATA%\Glose\config.json`): new fields must have a `#[serde(default)]`, so older config files keep loading. Never rename or remove a field without a migration.
- **Credential target, autostart registry value (`Glose`) and single-instance names** must not change without migrating existing installs.
- **Windows versions:** Windows 11 is the target. On older systems (Windows 10, Windows 11 before 22H2), features such as the Acrylic backdrop must degrade gracefully, never crash or block startup.

## UI rules

- Use the Slint `fluent` style and the `Palette` global for colors, so light and dark themes keep working. Check both themes after any UI change.
- Icons use the **Segoe Fluent Icons** font. The software renderer has no emoji fallback: emoji and other symbol characters render as empty boxes.
- Everything that can be clicked in the settings also works with the keyboard, and has an `accessible-role` and an `accessible-label`.
- Error messages use `error-color`, which is readable (4.5:1) in both themes.
- Every icon button needs a `label`: it is its tooltip and its name for screen readers.
- Keep the popup keyboard-friendly: Escape closes it, focus lands in the source text box when it opens.
- UI text is English (see [Language](#language)), short and plain.

## Branding and licensing

- Glose is **not** an official DeepL product. Do not use DeepL's logo, colors or name as the app's branding. Mentioning that Glose uses the DeepL API is fine.
- Glose's own code is under the [MIT license](LICENSE). Slint is used under its own license; keep the attribution note in the README.
- Only add dependencies whose license is compatible with distributing Glose under MIT. GPL or AGPL dependencies are not allowed.

## Git workflow

- Default branch: `main`. The repository uses **SHA-256** object format, so tools must support it.
- Commits are authored as **BeBanana1** (`231571167+BeBanana1@users.noreply.github.com`, set in the local git config). Do not change the author identity.
- Commit messages: English, imperative mood, short summary line (≤ 72 characters), blank line, then the why if useful. Example: `Add configurable global hotkey`.
- One logical change per commit. Run the checks from [Build and checks](#build-and-checks) first.
- Never commit `target/`, `dist/` or other build output.
- Agents must not push, force-push, rewrite published history, create releases or change repository settings unless explicitly asked.

## Manual test checklist

The unit tests (`cargo test --release`) cover the logic that needs neither Windows nor the network, and must stay that way: they never touch the real clipboard, credential, registry or config file. There are no automated tests for the Win32 and UI behavior. After a change that touches them, check by hand:

1. First launch with no API key opens the settings view.
2. Saving a valid key (with **Save**, or Enter in the field) shows the monthly usage; an invalid key shows a clear error; saving an empty field removes the key.
3. Selecting text in another app and pressing the hotkey opens the popup near the cursor with the translation.
4. Text already in the target language is translated to the fallback language.
5. Editing the source text re-translates after a short pause.
6. Escape and clicking elsewhere close the popup; the pin keeps it open, and in the same place when the hotkey is pressed again. Ctrl+Enter copies the translation and closes the popup.
7. Launching the executable again while it runs shows the popup instead of starting a second instance.
8. Changing the hotkey works, with the mouse and with the keyboard (Tab, then Enter or Space), and a hotkey already used by another app is rejected with a message.
9. The autostart option is off on first launch, and adds and removes the `Glose` value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
10. The UI looks right in both light and dark Windows themes, with the Acrylic backdrop on Windows 11.
11. Idle private memory is still under 15 MB.
12. In Windows Terminal, pressing the hotkey with nothing selected while a command runs does not stop it.
13. Pressing the hotkey with nothing selected shows the clipboard text without translating it, until **Translate** or Ctrl+Enter is pressed.
14. With an application that takes 1 or 2 seconds to copy (a very large selection in a spreadsheet, for example), the popup opens at once, then translates the selection when it comes, and the clipboard is restored.
