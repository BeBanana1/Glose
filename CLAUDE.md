# CLAUDE.md

The general rules of this repository, shared by every AI agent and human contributor, are in AGENTS.md and apply in full:

@AGENTS.md

The rules below are specific to Claude (Claude Code and other Claude-based agents). They add to AGENTS.md and never override it.

## Communication

- Talk to the user in **French**, the language they write in. Everything that goes into the repository (code, comments, UI strings, docs, commit messages) stays in **English**, as AGENTS.md requires.
- Before an action that is hard to undo or visible to others (release, force-push, deleting files or branches, changing GitHub settings), ask first, unless the user explicitly asked for that exact action. Regular commits and pushes are covered by the standing permission below.
- When a point of the task is unclear or a choice is uncertain, ask the user instead of guessing.

## GitHub account

- This repository belongs to the **BeBanana1** GitHub account. The machine also has a school account (Guenin04) logged in to `gh`.
- The user's PowerShell profile picks the right `gh` account automatically, but Claude's shells do not load that profile. Always pass the token explicitly:
  - Git Bash: `GH_TOKEN=$(gh auth token --user BeBanana1) gh ...`
  - PowerShell: `$env:GH_TOKEN = gh auth token --user BeBanana1; gh ...; Remove-Item Env:GH_TOKEN`
- Never print a token in the output.
- Never change the git author identity in the local config. Keep the `Co-Authored-By` trailer that Claude Code adds to commit messages.

## Running and testing the app

- Glose is a **single-instance** app. Launching it while an instance runs only shows the existing popup, so a new build is not actually tested. Stop the running instance first, and only stop instances you started yourself (by PID), unless the user asks otherwise.
- `dist/Glose.exe` is the copy the user runs, and the autostart entry may point to it. After a release build the user should try, stop the instance, copy `target/release/glose.exe` to `dist/Glose.exe`, then start it again with `--background`.
- Testing must not damage the user's real setup:
  - never read, print, overwrite or delete the real API key in Windows Credential Manager;
  - if a test run creates or changes `%APPDATA%\Glose\config.json` or the `Glose` autostart registry value, restore them afterwards;
  - when writing a test `config.json`, write it without a BOM (`[IO.File]::WriteAllText`): Windows PowerShell's `Set-Content -Encoding utf8` adds one, and Glose then silently falls back to the default config;
  - temporary debug or preview code must be removed before committing.
- To check the UI, take a window screenshot of the running app. Slint windows ignore simulated clicks while in the background, so visual checks of other views may need a temporary preview flag (removed afterwards) or the user's help.
- Mark the manual checklist items from AGENTS.md that you could not verify yourself, and tell the user which ones remain.

## Working style

- Run `cargo fmt --check`, `cargo clippy --release --all-targets`, `cargo test --release` and `cargo build --release` before every commit, and fix all warnings.
- Measure idle private memory (`(Get-Process Glose).PrivateMemorySize64`) after any change that could affect it, and report it.
- Keep commits small and logical, as described in AGENTS.md.
- **Standing permission to commit and push:** when you finish a task the user asked for and the checks pass, commit it and push to `origin` without asking. This counts as the explicit request AGENTS.md requires for pushing. It does not cover force-pushes, rewriting published history, releases or repository settings.
- If you are unsure about part of the work (behavior, design choice, untested area), ask before committing it.
