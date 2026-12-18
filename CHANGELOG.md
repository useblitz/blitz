# Changelog

This project follows Keep a Changelog and Semantic Versioning.

## Unreleased

### Fixed

- Keep sessions alive under heavy input and reduce stalls during history export, search
  and terminal redraws. Closing a tab retains space in the client queue during bursts.
- Stop built-in model transfers and startup when cancelled. Dismissing an AI question
  cancels its request.
- Verify cached update archives before extraction and staged programs before restart.
- Skip disabled plugin payloads and bound plugin actions, archive extraction and storage.
  Plugins can store 16 MiB across 256 files. Existing files are preserved.

### Added

- Run local shells in a native terminal with Ghostty VT, scrollback, output search,
  mouse selection, clipboard support and bracketed paste.
- Arrange tabs horizontally or vertically, drag them between windows and dock them into
  nested splits. Rename, pin, group and filter tabs with the keyboard or pointer.
- Keep shells running through frontend restarts with a per-user session server. Restore
  window layouts and optionally recover encrypted terminal history.
- Launch managed PowerShell and Nushell installations, use system shells and open elevated
  sessions. Start new tabs in the current directory when the shell reports it.
- Find actions and recall shell commands or visited directories from the Command Bar.
  Toggle command and directory history together under **Settings > General > History**
  (`terminal.history`); when enabled, Tab cycles through commands, command history and
  directory history. Click addresses, files and folders in terminal output to open them.
- Optionally ask a local model or OpenRouter for a command or an explanation, at the
  cursor. Ask AI is off by default and never runs a command. It knows your system, shell and
  the folder the shell reports.
- Choose the built-in Nanbeige4.3 3B model for Ask AI. Blitz downloads it with a private
  llama.cpp server once and starts it in the background while you are idle. Plugins can
  contribute further models and runtimes.
- See fonts, shells, models and updates download in a striped indicator in the tab bar, with
  their progress where the size is known. The indicator keeps its width and a short label.
- Update direct installs in place: Blitz downloads new releases in the background, verifies
  them and offers to restart, keeping shells running when the release allows. Turn it off with
  `ui.auto_update`. Copies from Scoop, Homebrew and other package managers are left to them.
- Publish release builds for Windows x64, macOS on Apple silicon and Linux x64 whenever the
  version changes on `main`.
- Scroll full-screen programs with the wheel, and show them on the theme's background.
- Drag a text selection past the terminal's edge to scroll, and copy all of it.
- Choose Off, Subtle or Strong for smooth scrolling and smooth typing.
- Customize themes, fonts, tab layout and motion in Settings or a live-reloaded
  TOML file. Switch between English and German.
- Install plugins from GitHub and manage their permissions. Bundled WebAssembly plugins
  include Snake and a read-only SQLite Browser with a sample database. Both are off by default.
- Troubleshoot sessions with rotating local logs and optional activity summaries.
