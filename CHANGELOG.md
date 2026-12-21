# Changelog

This project follows Keep a Changelog and Semantic Versioning.

## Unreleased

## [0.6.0] - 2026-12-21

Updating ends running shells, because the session protocol changed.

### Added

- Drop files or folders onto a pane to type their paths, quoted for its shell.

### Changed

- Send screen updates between the session server and windows in under a third of the bytes,
  and copy only the rows that changed.
- Draw a flood of output at a steady rate, and never let screen updates queue up behind a
  slow window.
- Stop waking several times a second to look for work while nothing happens.
- Onboarding opens on a welcome screen with animated pixel art and offers to take the
  defaults right away. It then walks through shell, look, privacy and Ask AI one page at a
  time, previews the chosen theme and font, downloading the font as you pick it, and shows a
  few shortcuts while the rest downloads. Enter moves on.

### Fixed

- Keep other shells running when the terminal of one fails, which used to end the session
  server and every shell with it.
- Show the clipboard permissions, **mkdir** entering the new folder and the tool rulesets as
  switches in Settings, not as fields reading `true` or `false`.
- Start Xonsh from a deeply nested profile folder on Windows, where it ended at once with
  `FileNotFoundError` while caching its startup script.

## [0.5.0] - 2026-12-21

Updating ends running shells, because the session protocol changed.

### Added

- Show inline images from programs that use the iTerm2 protocol or Sixel, such as yazi's file
  previews, and from programs that use Kitty graphics. Blitz now names itself iTerm2 compatible
  when a program asks.
- Run shells on Windows in OpenConsole 1.25, shipped with Blitz, instead of the ConPTY built
  into Windows, which drops Sixel and Kitty graphics. A copy updating from an earlier release
  keeps the built-in one until its following update.
- Send mouse clicks and movement to programs that track the mouse. Hold Shift to select text
  instead.
- Let programs copy to the clipboard with OSC 52 (`terminal.clipboard_write`, on by default),
  and read it where allowed (`terminal.clipboard_read`, off by default).
- Open OSC 8 hyperlinks to web and mail addresses and local files, and links that wrap across
  rows.
- Show double, curly, dotted, dashed and colored underlines, strikethrough, overline, faint and
  blinking text.
- Show a different tip in the shell banner of each new tab, such as how to open a file with
  `open`. Tips that depend on a setting you turned off are left out.

### Changed

- Redraw the banner's logo from the app icon in `#` characters, nine rows tall, so the bolt is
  recognizable.

## [0.4.0] - 2026-12-21

### Added

- Show a compact Blitz banner with the Blitz and shell versions when a new PowerShell, Nushell
  or Xonsh tab opens (`terminal.banner`, on by default).
- Adapt `mkdir <dir>` in PowerShell, Nushell and Xonsh to enter the created directory and
  print a muted note naming the setting (`terminal.mkdir_cd`, on by default).
- Support a top-level `icon` field in plugin manifests (`.svg` or `.png`) and bundle icons for
  the `direnv`, `eza` and `hyperfine` plugins.
- Add a refresh button beside the Plugins folder button in **Settings > Plugins** and sort
  managed plugins alphabetically by name.

### Changed

- Fall back to Symbols Nerd Font Mono by default (`terminal.font_fallbacks`), so Oh My Posh,
  Starship and other prompt themes show their icons instead of empty boxes with any terminal
  font. It downloads once, on first use. Files that set `font_fallbacks` keep their list, and
  `font_fallbacks = []` turns fallbacks off.
- Change the Command Bar shortcut from `Ctrl+Shift+K` (`Cmd+K` on macOS) to `Ctrl+Shift+P`
  (`Cmd+Shift+P` on macOS).

### Fixed

- Ctrl+C interrupts programs again on Windows. The session server was started in its own
  process group, which turned Ctrl+C off for every shell it launched, and child shells now
  clear the ignore-Ctrl+C flag before spawning. Shells already running keep ignoring it until
  the session server restarts (close every Blitz window and tab).

### Removed

- Remove the Linux-only try plugin. Its saved settings are no longer used.

## [0.3.0] - 2026-12-19

### Added

- Let a tool package pin a whole archive tree with `runtime_sha256`, like a portable
  shell, so a tool that needs the files beside its program installs and verifies the
  entire tree instead of extracting its program alone. GitHub tag archives, which start
  with a pax global header, now unpack too.
- Let plugins declare user settings (`[[contributes.settings]]`: toggle, choice or text,
  with an optional environment variable each) shown as real controls under the plugin's
  row in Settings > Plugins, stored in `prefs.json` and applied to new tabs, and startup
  snippets (`[[contributes.shell_init]]`) that Blitz concatenates into a generated
  `blitz-init` file sourced by PowerShell, Nushell and Xonsh at startup, so prompt and
  key-binding tools such as Starship, Oh My Posh, zoxide and fzf can hook in.
- Give the try plugin settings for what the pinned try script reads: commit
  automatically (`-y`, off by default, so try still asks first), no network access
  (`-x`), one pattern excluded from its summary and commit (`-E`), and the shell it
  runs commands with (`TRY_SHELL`). PowerShell (`& try`) and Xonsh startup wrappers
  pass the configured flags before your own, so an explicit `-n` still wins; Nushell
  cannot define a command named `try`, so there `^try` runs it without the settings.
- Apply bundled speed and resilience settings for common tools (Git, npm, Cargo, pip,
  uv, Yarn and pnpm) to new tabs, only for variables not already set. Turn the feature
  off with `terminal.tool_rulesets`.
- Add an Installed plugins heading to Settings > Plugins with a Plugins folder button that
  opens the folder installed plugins live in.

### Changed

- Download runtime layers concurrently (up to four at a time), reuse HTTP connections across
  ordinary downloads and within each cancellable install, and read remote archive members in
  larger 8 MiB ranged blocks with a bounded cache.
- Download large files, such as built-in models and update archives, with up to four parallel
  range requests instead of one sequential stream. Completed segments are recorded next to
  the partial file, so an interrupted transfer resumes where it stopped; older partial files
  resume from their existing prefix. Servers that ignore ranges still fall back to a single
  stream, and the full SHA-256 check before publication is unchanged.

## [0.2.0] - 2026-12-19

### Added

- Check for updates on demand from the Blitz menu or the new **Settings > Updates** page,
  which shows the running version, the last check's outcome and the changelog shipped with
  this build.
- Choose from four Vim themes and eleven Zed themes across One, Ayu and Gruvbox.
- Add dark and light themes for Claude Code, DeepSeek Harness and Mistral Vibe, plus both
  Claude Code Daltonized variants.
- Launch Xonsh 0.25.0 on a private, isolated Python 3.13 on Windows, macOS and Linux.
- Put command-line tools on `PATH` in every new tab with opt-in tool plugins for hyperfine,
  eza (Windows x64 and Linux), direnv and try (Linux). Plugins can contribute tools, either
  archives or programs downloaded as they are, and portable shells can add pinned layers such
  as Python wheels.
- Choose a language, shell, theme, font, history preferences and optional AI help in
  onboarding or from Settings. The first terminal waits for the selected downloads and
  opens with the chosen shell. Concurrent transfers share a single progress bar. Shells
  describe themselves in onboarding, and new profiles start with Nushell.
- Try fonts in the Type Tester at the bottom of the font menu, which now stays open while
  you pick. It replaces the font preview card in Settings.
- Choose the Hack, Intel One Mono, Maple Mono and Monaspace fonts.
- Search files and folders with Everything from the Command Bar when the Everything
  plugin is installed and its Local IPC permission is granted: choosing a file inserts
  an `open` command and a folder a `cd` command at the prompt, without pressing Enter.
  WebAssembly plugins can now contribute Command Bar searches of their own.

### Fixed

- Keep sessions alive under heavy input and reduce stalls during history export, search
  and terminal redraws. Closing a tab retains space in the client queue during bursts.
- Stop built-in model transfers and startup when cancelled. Dismissing an AI question
  cancels its request.
- Verify cached update archives before extraction and staged programs before restart.
- Skip disabled plugin payloads and bound plugin actions, archive extraction and storage.
  Plugins can store 16 MiB across 256 files. Existing files are preserved.
- Correct bundled theme colors to better match their sources. Sublime Sixteen now uses
  its original light background, and Monokai shows yellow strings and green function names.

## [0.1.0] - 2026-12-18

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
