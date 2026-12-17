# Changelog

This project follows Keep a Changelog and Semantic Versioning.

## Unreleased

### Added

- Run local shells in a native terminal with Ghostty VT, scrollback, output search,
  mouse selection, clipboard support and bracketed paste.
- Arrange tabs horizontally or vertically, drag them between windows and dock them into
  nested splits. Rename, pin, group and filter tabs with the keyboard or pointer.
- Keep shells running through frontend restarts with a per-user session server. Restore
  window layouts and optionally recover encrypted terminal history.
- Launch managed PowerShell and Nushell installations, use system shells and open elevated
  sessions. Start new tabs in the current directory when the shell reports it.
- Find actions and recall shell commands from the Command Bar. Open links and reveal files
  directly from terminal output.
- Customize themes, fonts, tab layout and motion in Settings or a live-reloaded
  TOML file. Switch between English and German.
- Install plugins from GitHub and manage their permissions. Bundled WebAssembly plugins
  include Snake and a read-only SQLite Browser with a sample database. Both are off by default.
- Troubleshoot sessions with rotating local logs and optional activity summaries.
