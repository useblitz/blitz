# Blitz

[![CI](https://github.com/useblitz/blitz/actions/workflows/ci.yml/badge.svg)](https://github.com/useblitz/blitz/actions/workflows/ci.yml)

Blitz is a native Rust terminal emulator in development for Windows, macOS, and Linux.
The goal is immediate input, persistent sessions, and a customizable interface with a single
continuous window surface.

## Project status

Blitz opens a window of terminal tabs. Each tab runs a local shell through a PTY with
Ghostty's terminal engine. Tabs can be reordered by dragging, dragged out into a new window
or onto another Blitz window, renamed in place, pinned, and managed from a context menu. The
terminal supports scrollback, mouse selection, and the clipboard. Development has been
verified on Windows. See the [architecture notes](docs/architecture.md) for details
on session management and performance.

Tabs split into panes, and each pane stays a tab. Split from the terminal menu or with the
keys below. A pane can be resized, maximized or closed. Drag a tab over the terminal to
place it beside the pane under the pointer, or near the border along a whole edge. Drag a
pane's tab along the strip to give it back its own tab. A tab's menu can also split it with
the current tab or move it out of its split. One fill in the strip spans the tabs on screen.
The focused pane's label is brightest, and the other panes are dimmed. A split out of view
keeps an outline around its tabs.

Hover any tab in a split or its colored stripe to expand the stripe. Click the
double arrow to show a single **Group** tab with a copy icon. Expanding restores the
individual titles. The stripe uses the theme's warning color until customized. Click the
stripe again to expand. The tab menu and Ctrl+Shift+G (Cmd+Shift+G on macOS) do the same.
Panes keep running and remain visible. Searching titles temporarily shows matching tabs
even in collapsed groups. Changing the split membership or reopening the window expands it.

Shells run in `blitz-server`, a background process that Blitz starts when needed. Closing a
tab or the window ends its shells. If the window crashes, the shells keep running, and the
next Blitz you open shows them again with their output. The server exits on its own once no
shells or windows remain.

Use **Restart Blitz** in the new-tab dropdown to reconnect to running shells. For a manual
update, choose **Quit and keep shells running**, install the compatible frontend and reopen
Blitz. This leaves ordinary jobs running in the session server, including jobs in other
windows. Elevated shells end with their frontend. The server must stay running and the new
frontend must support its IPC version. A reboot or replacing a running server ends continuity.

Output search starts at the newest match. It searches each displayed row separately, including
scrollback. An exclamation mark indicates an invalid or overly complex expression.
The two scopes remember separate queries in memory.

Ctrl-click (Command-click on macOS) an HTTP or HTTPS address to open it. Click a file or
directory with the same modifier to reveal it in the file manager. Relative paths use the
shell's reported directory or its launch folder. Compiler locations like `src/main.rs:12:3`
work too. Detection uses a single visible word on one row.

Right-click a terminal tab and expand **Tab color** for its border or **Group color** for
the line connecting a split. Each has six theme accents and an independent Default reset.
New panes inherit the group line. Leaving a split preserves the tab's own color.
Shells emitting OSC 133 or 633 execution markers can trigger a close warning even for builtins.
Blitz also checks for child processes.

The next start brings back your tabs, their names, pins, order and splits. Each tab's output
returns above a new shell, which starts in the folder the old one last reported through
OSC 7 or OSC 9;9 (Nushell, fish and Blitz's bundled PowerShell and Command Prompt profiles
report it; other shells can through their prompt). The output is
encrypted with a key kept in the system's credential store (Credential Manager, Keychain or
the Secret Service) and deleted once shown. Set `restore_history = false` under `[terminal]`
to keep only the layout.

Open the chevron next to **+** and click the current shell to expand the list. Choose a shell
to collapse the list and save it for new tabs. The same menu has an **Open in current path**
toggle, also saved in `prefs.json`. When it is on, new tabs start in the focused tab's last
reported folder, falling back to the shell's own launch directory when unknown. The bundled
shells report their folder automatically; other shells can emit OSC 7 or OSC 9;9 in their
prompt. Shells come
from the bundled plugins in [`plugins`](plugins). Each plugin declares
the operating systems it supports. "System default" is
PowerShell 7 if installed, then Windows PowerShell, or `$SHELL` elsewhere. Set `BLITZ_SHELL`
to an executable path to override it.

Choose **PowerShell** or **Nushell** in the chevron menu, then open a tab with **+**.
Blitz downloads and verifies a private copy on first use. Later launches work offline.
The tab shows a spinner during setup. Neither shell needs administrator access, a system
installation or a PATH change. Both support Windows, macOS and Linux on x64 and ARM64.

- [PowerShell 7.7.1](https://github.com/PowerShell/PowerShell/releases/tag/v7.7.1) includes
  the portable runtime and modules. It skips system startup profiles and uses
  `profiles/blitz.powershell/pwsh/profile.ps1` if present. PSReadLine history lives in
  `history.txt` alongside it. **Windows PowerShell** remains a separate system option.
- [Nushell 0.117.0](https://github.com/nushell/nushell/releases/tag/0.117.0) installs its
  main executable and keeps configuration, history and the plugin registry in
  `profiles/blitz.nushell/nu`.

Profile paths are relative to the Blitz data directory. On Windows this defaults to
`%LOCALAPPDATA%\Blitz`. Set `BLITZ_DATA_DIR` to change the data root. A shell still has your
normal user permissions and inherits the session server's environment.

## Getting started

Install stable Rust and [just](https://just.systems/). On Linux, install ALSA development headers
(`libasound2-dev` on Ubuntu) and see the windowing packages
in [CI](.github/workflows/ci.yml). Both Wayland and X11 are enabled.

```sh
just run
```

Run `just release` to build optimized binaries without launching Blitz. Keep `blitz` and
`blitz-server` together in `target/release/` or copy both to the same directory. Run
`just dist` for distributable binaries with fat LTO, a single codegen unit, stripped
symbols, and abort-on-panic in `target/dist/`.

| Input | Action |
| --- | --- |
| Ctrl+Shift+K (Cmd+K on macOS) | Open or close the Command Bar. Tab switches between commands and shell history. |
| Ctrl+Shift+T, plus button, double-click empty ribbon space | New tab |
| Ctrl+F (Cmd+F on macOS), magnifier | Find output in the focused terminal. Enter and Shift+Enter cycle through matches. Escape in the field restores the viewport. |
| Alt+Down in search, scope dropdown | Switch between Terminal and Tabs. For output, toggle case sensitivity, whole words or regular expressions. |
| Ctrl+Shift+F (Cmd+Shift+F on macOS) | Filter tabs by title. Enter selects the first match. Tab or clicking away keeps the filter. Escape in the field or the cross closes search and restores all tabs. |
| Ctrl+Shift+Space, chevron button | New-tab menu and shell choice |
| Ctrl+, | Open or focus the Settings tab |
| Ctrl+Shift+W, middle-click | Close tab or pane |
| Ctrl+Shift+R | Reopen closed tab |
| Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+PageDown, Ctrl+PageUp | Next or previous tab |
| Ctrl+Shift+Left, Ctrl+Shift+Right | Move tab, or a whole split |
| Alt+Shift+D, Alt+Shift+R, Alt+Shift+B | Split along the longer edge, right, or down |
| Alt+Arrow, click a pane | Focus the pane in that direction |
| Alt+Shift+Arrow, drag a divider | Move a divider; double-click it to share space equally |
| Ctrl+Shift+Enter | Maximize the pane or restore the split |
| F2, double-click a tab | Rename tab; Enter commits, Escape cancels |
| Shift+F10, right-click | Tab or terminal menu |
| Drag, double-click, triple-click | Select cells, a word, or a line |
| Ctrl+C with a selection, Ctrl+Shift+C | Copy |
| Ctrl+Shift+V | Paste |
| Shift+PageUp, Shift+PageDown, wheel | Scroll history |

On macOS, Cmd replaces Ctrl+Shift, and panes use iTerm's keys: Cmd+D and Cmd+Shift+D split,
Cmd+Option+Arrow focuses, Cmd+Option+Shift+Arrow moves a divider and Cmd+Shift+Enter
maximizes. Alt+Arrow and Alt+Shift+Arrow reach the shell unless a split is on screen.
`BLITZ_REDUCED_MOTION=1` turns animation off.

### Command Bar

Open **Command Bar** from the new-tab dropdown or press **Ctrl+Shift+K** (**Cmd+K**
on macOS). Type a few letters, such as **ntb** for **New tab**. Use **Up** and **Down**
to move, then **Enter** or a click to choose. **Escape** clears the search first and closes
the bar when the field is empty.

In a terminal, press **Tab** or click **Command history** to search the launched shell's saved commands.
The query stays in place. Choosing a line pastes it at the cursor without pressing Enter.
Use this at a shell prompt. The foreground program receives the text just like an ordinary paste.

History reads the usual PSReadLine, Bash and Zsh files and the private PowerShell and Nushell
text histories on demand. Other sessions using the same profile may contribute entries. Shells
that save on exit may omit recent commands. Custom paths, SQLite history and administrator tabs
are unsupported. Blitz keeps no history file of its own for this feature. Search covers up to
500 distinct recent lines from the last 512 KiB, with the newest 40 matches shown.

### WebAssembly plugins

Blitz bundles **Snake** and **SQLite Browser**. Both are off by default. Turn either one on
in **Settings → Plugins** to add it to the new-tab menu. Plugin tabs restore with the rest
of the window layout and keep their state in a private folder under the Blitz data directory
(`plugin-data/<plugin-id>`).

**SQLite Browser** reads SQLite 3 files directly, without `sqlite3`. Open it from the new-tab
menu, press **o** or click **[ Open database ]**, and choose a `.db` file up to 8 MiB. Click or
use the arrow keys to choose a table, **Tab** to focus the SQL bar, and type a query. Supported
read-only statements are `SELECT *`, a column list, or `count(*)`, with optional `WHERE`
(`=`, `!=`, `<>`, `<`, `<=`, `>`, `>=`, `LIKE`, `IS NULL`, `IS NOT NULL`), `ORDER BY`, `LIMIT`
and `OFFSET`. **Enter** runs the query, **Escape** clears a result, the wheel scrolls rows, and
**Ctrl+C** copies the selected cell. The last opened database is kept in the plugin's private
storage and reopens when the tab returns.

A database to try ships in
[`plugins/blitz.sqlite-browser/sample.db`](plugins/blitz.sqlite-browser/sample.db). The plugin
requests `custom_tabs`, `keyboard_input`, `mouse_input` and `filesystem`; an installed copy stays
inactive until you grant them in **Settings → Plugins**. The executable plugin API provides a
theme-aware character grid with bold, italic and underline style bits, Unicode text and paste
callbacks, extended keys, pointer clicks and wheel events, clipboard copy, plugin-private file
storage, and a native file picker. Terminal read/write and network calls remain reserved.

### Settings

Press **Ctrl+,** (**Cmd+,** on macOS) or choose **Settings** from the new-tab menu.
Switch categories using the tabs below the heading. With the category strip focused,
**Left** and **Right** switch tabs. In narrow panes, choose a category from the dropdown.

Start typing to search Appearance, Text and Terminal by name, description or TOML key. **Ctrl+F**
(**Cmd+F** on macOS) focuses search. **Escape** clears the search and returns to the previous
category. Press **Tab** to move between controls and **Enter** to edit or choose a value.
Use **Up** and **Down** to step numeric values. **Enter** commits a field and **Escape**
cancels the edit. Changed settings have a **Reset** button.

The tab saves changes to `settings.toml` and preserves comments. Use the code icon beside
search to edit the file in your system editor.
Saved changes apply right away. A value Blitz cannot use falls back to its default, and a file
that does not parse is ignored until fixed; either way a warning in the tab bar lists what and
where. The file is in `%APPDATA%\Blitz` on Windows, `~/Library/Application Support/Blitz` on
macOS and `~/.config/blitz` on Linux, or in `BLITZ_CONFIG_DIR` if set. Choices made in menus,
such as the shell, are kept beside it in `prefs.json`.

To display the interface in another language, set `language` under `[ui]` to a locale code.
English is built in, and the bundled `blitz.de` plugin supplies German; choose it from the
**Language** control in Settings or write:

```toml
[ui]
language = "de"
```

Language plugins declare `[contributes.localization]` in `plugin.toml` with a `locale` tag
such as `de` and a TOML `strings` file. Sections in the file flatten to dotted keys such as
`menu.new_tab`. Missing keys and placeholder mismatches fall back to English, and an unknown
language tag shows a settings warning and uses English.

To stack tabs down the left edge, set `vertical_tabs = true` under `[ui]`. Horizontal tabs
are the default. You can also choose terminal fonts in the same file.

```toml
[ui]
vertical_tabs = true
tab_title = "automatic"
tab_width = 180
tab_height = 26
font_size = 12
compact = false
always_on_top = false
theme = "Sublime Mariana"
border_radius = 7
sounds = true
sound_pack = "Blitz Sounds"
glass = false
language = "de"

[terminal]
confirm_close = true
font_size = 12
font_weight = 400
letter_spacing = 0
ligatures = true
padding_x = 18
padding_y = 11
font_family = "JetBrains Mono"
font_fallbacks = ["Symbols Nerd Font Mono"]
anti_aliasing = "grayscale"
```

Blitz checks for direct child processes of the shell before closing tabs, panes or a
window. One prompt covers the entire group. Cancel keeps all tabs open. If the check
fails, Blitz asks before closing. Shell built-ins and detached processes may go undetected.
Set `terminal.confirm_close = false` to skip this check.

Choose `automatic` for the shell-reported title, `shell` for the executable's friendly name,
`folder` for the last directory component, `path` for the full directory, or `shell-folder`
for both shell and folder. Directory modes use the shell name until a folder is reported.
Manual names take precedence. Clear a manual name to resume automatic titles.

The interface and terminal have independent font sizes in pixels. Letter spacing adds
pixels to each terminal cell. Ligatures depend on the font and platform. Tab width limits
horizontal tabs, and tab height applies in both orientations. Compact mode hides the strip
and reduces pane padding. Move the pointer near the top edge to reveal the ribbon, or near
the left edge for vertical tabs. Open Settings with **Ctrl+,** (**Cmd+,** on macOS) to bring
the controls back. Always on top is currently available on Windows.

Choose one `ui.theme` for the whole window. **Blitz Dark** is the default. Also available are
**Blitz Light**, **Sublime Monokai**, **Sublime Mariana**, **Sublime Breakers**,
**Sublime Sixteen**, **Sublime Celeste**, **TextMate Twilight**, **TextMate Mac Classic**,
**Atom One Dark**, **Atom One Light**, **JetBrains Darcula**, **JetBrains IntelliJ Light**,
**Neovim Tokyo Night**, **Neovim Tokyo Night Storm**, **Neovim Tokyo Night Day**,
**VS Code Dark+**, **VS Code Light+**, **VS Code Dark Modern**, the OS defaults
**Campbell**, **Ubuntu** and **macOS Basic**, and the
Xcode presets: **Xcode Dark**, **Xcode Light**, **Xcode Midnight**, **Xcode Bare**,
**Xcode Basic**, **Xcode Civic**, **Xcode Classic Dark**, **Xcode Classic Light**,
**Xcode Dusk**, **Xcode High Contrast Dark**, **Xcode High Contrast Light**, **Xcode Low Key**,
**Xcode Presentation Dark**, **Xcode Presentation Light**, **Xcode Printing**,
**Xcode Spartan**, and **Xcode Sunset**. Save the file to
recolor open tabs, menus and existing ANSI output. Syntax colors share the theme’s ANSI slots.
Shells and editors that send their own RGB colors keep them.

Set **Border radius** in Settings or use `ui.border_radius` to adjust control corners from 0
(square) to 13 px. The default is 7 px.

Closing the last tab opens a fresh terminal by default. Turn off **Keep window open** under
**Settings → Appearance** or set `ui.new_tab_on_last_close = false` to close the window instead.
Closing the window directly or exiting the shell still works as before.

**Tab sounds** play by default when you open or close terminal tabs. Switching tabs,
searching, restoring sessions and automatic shell exits stay silent. Choose **Blitz Sounds** or the softer, lower **Wood**
profile in Settings, or turn sounds off. Both play locally. Sound plugins ship as bundled
manifests. See [Blitz Sounds](plugins/blitz.sounds/plugin.toml) for the format.

**Glass** is off by default. Turn it on for native blur and a translucent background
that adjusts to keep your theme readable. Support depends on the desktop compositor
and system transparency preferences. Remove obsolete `ui.glass_opacity` and
`ui.glass_blur` entries from existing files to avoid unknown-setting warnings.

**Smooth cursor and typing** is on by default. Set `ui.smooth_typing = false` to disable
the terminal cursor glide and character fade. **Reduce motion** also disables both effects.

Geist and Geist Mono are bundled. Blitz uses installed families first and downloads missing
plugin fonts on demand. The catalog includes JetBrains Mono, Cascadia Mono, Zed Mono,
Iosevka, IBM Plex Mono, Fira Code and Symbols Nerd Font Mono. The last supplies Nerd Font
icons. Leave the font settings at their defaults to use Geist Mono without a download.

Terminal text smoothing changes as you save. The default `"subpixel"` uses RGB smoothing on
supported displays and falls back to grayscale elsewhere. Choose `"grayscale"` for neutral
edges without color fringing. Tabs and menus follow the system setting.

By default (`terminal.open_command = true`), new tabs provide an `open <file>` command across
shells that opens files, folders and URLs in their default application. Set `open_command = false`
under `[terminal]` to disable it (and restore Nushell's built-in `open`).

For development, install the remaining checks.

```sh
rustup component add rustfmt clippy
cargo install --locked cargo-deny
just check
```

For a quick test with Rust alone, run `cargo test --locked --workspace`. `just run` builds
`blitz-server` before starting Blitz, which looks for it beside its own executable. A running
server locks that file, so close every Blitz window before rebuilding the server. Set
`BLITZ_SERVER_DIR` to a folder of your own to run a separate server, for example while testing.

- [Contributing and engineering standards](CONTRIBUTING.md)
- [Product scope and roadmap](docs/product.md)
- [Architecture and performance](docs/architecture.md)
- [Design system and motion](docs/design-system.md)

## Troubleshooting a stalled session

Blitz writes local JSON Lines files in the logs folder under its data directory.
On Windows open `%LOCALAPPDATA%\Blitz\logs`. On macOS use
`~/Library/Application Support/Blitz/logs`. On Linux use
`$XDG_DATA_HOME/blitz/logs` (normally `~/.local/share/blitz/logs`).
`BLITZ_DATA_DIR` overrides the data root.

By default, the frontend and session server record startup, connection and session events,
failure categories, timing, platform, versions and short session tags. To turn logging off,
choose **Settings → Terminal → Log level → off**. The `terminal.log_level` setting accepts
`private` (default), `off` or `activity`. Each process reads it at startup. A running server
retains its level until it exits. The `BLITZ_LOG` environment variable takes precedence. The elevated server does not write logs.

For an intermittent stall, save your work and close all Blitz windows so the server also
picks up the new mode. From PowerShell in a development checkout, run:

```powershell
$env:BLITZ_LOG = 'activity'
just run
Remove-Item Env:BLITZ_LOG
```

Reproduce the problem and note the time. Compare the newest frontend and server files.
The first line gives the start time in Unix milliseconds. Add each record's `ms` to it.
Match the same `session` tag across files. Activity records summarize five-second windows
and list each observed stage once. Look across adjacent windows because the clocks start
independently. A short last window is written on normal shutdown.

- `input_queued` without `input_accepted` points toward the client or IPC connection.
- `pty_written` without `pty_read` means the terminal saw no response in that interval.
  A quiet command can be working normally.
- `pty_read` and `frame_produced` without `frame_sent` suggest checking the attachment or server.
- `frame_received` without `painted` can be expected for a hidden tab. Check the visible pane.
- `queue_overflow` means the log is incomplete. A missing stage alone cannot prove a hang.

No log mode stores command text, key values, output, URLs, paths, titles, environment
values, credentials or raw errors. Logs are plaintext and stay on this machine. Their timing
can reveal when you worked. Review files before sharing. Logs rotate at 1 MiB. On creation,
Blitz prunes inactive files older than seven days or beyond eight files per role. Close Blitz
and delete the logs folder to clear them. Session history is stored separately.

## License

Blitz is available under the [MIT License](LICENSE-MIT) or
[Apache License 2.0](LICENSE-APACHE), at your option. Third-party assets retain their own licenses.
