# Blitz user guide

[Build and run Blitz](../README.md#build-from-source) · [Keyboard shortcuts](#keyboard-shortcuts) ·
[Settings](#settings) · [Troubleshooting](#troubleshooting-a-stalled-session)

## Tabs and split panes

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

Right-click a terminal tab and expand **Tab color** for its border or **Group color** for
the line connecting a split. Each has six theme accents and an independent Default reset.
New panes inherit the group line. Leaving a split preserves the tab's own color.
Shells emitting OSC 133 or 633 execution markers can trigger a close warning even for builtins.
Blitz also checks for child processes.

## Sessions and history

Shells run in `blitz-server`, a background process that Blitz starts when needed. Closing a
tab or the window ends its shells. If the window crashes, the shells keep running, and the
next Blitz you open shows them again with their output. The server exits on its own once no
shells or windows remain.

Use **Restart Blitz** in the new-tab dropdown to reconnect to running shells. For a manual
update, choose **Quit and keep shells running**, install the compatible frontend and reopen
Blitz. This leaves ordinary jobs running in the session server, including jobs in other
windows. Elevated shells end with their frontend. The server must stay running and the new
frontend must support its IPC version. A reboot or replacing a running server ends continuity.

## Updates

Blitz installed from a release archive updates itself. A while after it starts, and every six
hours after that, it looks for a newer release on GitHub. **Settings > Updates** shows the
running version, the outcome of the last check and the changelog shipped with this build;
**Check for updates** there, or the row of the same name in the Blitz menu at the top left,
checks immediately. The menu opens Updates so you can see the result.
Manual checks work with automatic updates off, while
a copy a package manager owns only lists its changelog and says why it cannot check. A new
version downloads in the background, showing in the tab bar like other downloads, and is
checked against the SHA-256 its release lists. **Restart to update** then appears in the tab
bar; it opens a note that says what the restart does, and nothing is replaced until you
choose it there.

Running shells usually keep going through the restart. When a release changes how Blitz talks to
its session server, the note says so: the restart ends the shells like closing the window
does, and their tabs, folders and output come back.

Blitz never updates copies that a package manager owns, such as Scoop, Chocolatey, WinGet,
Homebrew, Nix or `cargo install`, nor copies in system folders like `/usr/bin`; update those
with their package manager. The folder holding Blitz must be writable for an update. To turn
updates off, switch off **Automatic updates** in Settings or write:

```toml
[ui]
auto_update = false
```

The next start brings back your tabs, their names, pins, order and splits. Each tab's output
returns above a new shell, which starts in the folder the old one last reported through
OSC 7 or OSC 9;9 (Nushell, fish and Blitz's bundled PowerShell and Command Prompt profiles
report it; other shells can through their prompt). The output is
encrypted with a key kept in the system's credential store (Credential Manager, Keychain or
the Secret Service) and deleted once shown. Set `restore_history = false` under `[terminal]`
to keep only the layout.

## Shells and profiles

Open the chevron next to **+** and click the current shell to expand the list. Choose a shell
to collapse the list and save it for new tabs. The same menu has an **Open in current path**
toggle, also saved in `prefs.json`. When it is on, new tabs start in the focused tab's last
reported folder, falling back to the shell's own launch directory when unknown. The bundled
shells report their folder automatically; other shells can emit OSC 7 or OSC 9;9 in their
prompt. Shells come
from the bundled plugins in [`plugins`](../plugins). Each plugin declares
the operating systems it supports. "System default" is
PowerShell 7 if installed, then Windows PowerShell, or `$SHELL` elsewhere. Set `BLITZ_SHELL`
to an executable path to override it.

Choose **PowerShell**, **Nushell** or **Xonsh** in the chevron menu, then open a tab with **+**.
Blitz downloads and verifies a private copy on first use. Later launches work offline.
The tab shows a spinner during setup. None of them needs administrator access, a system
installation or a PATH change. All support Windows, macOS and Linux on x64 and ARM64.

- [PowerShell 7.7.1](https://github.com/PowerShell/PowerShell/releases/tag/v7.7.1) includes
  the portable runtime and modules. It skips system startup profiles and uses
  `profiles/blitz.powershell/pwsh/profile.ps1` if present. PSReadLine history lives in
  `history.txt` alongside it. **Windows PowerShell** remains a separate system option.
- [Nushell 0.117.0](https://github.com/nushell/nushell/releases/tag/0.117.0) installs its
  main executable and keeps configuration, history and the plugin registry in
  `profiles/blitz.nushell/nu`.
- [Xonsh 0.25.0](https://github.com/xonsh/xonsh/releases/tag/0.25.0) runs on a private
  Python 3.13 that ignores any installed Python and its packages. Its configuration (`rc.xsh`),
  history and cached bytecode live in `profiles/blitz.xonsh/xonsh`. The first start compiles
  xonsh and takes a little longer. On Linux the runtime needs a case-sensitive file system.

Profile paths are relative to the Blitz data directory. On Windows this defaults to
`%LOCALAPPDATA%\Blitz`. Set `BLITZ_DATA_DIR` to change the data root. A shell still has your
normal user permissions and inherits the session server's environment.

### Tools

Enable a tool plugin under **Settings → Plugins** to put its program on `PATH` in every new
tab, whichever shell it runs. Blitz downloads and verifies it in the background; tabs opened
before that finishes start without it.

- [hyperfine 2.0.0](https://github.com/sharkdp/hyperfine) benchmarks commands.
- [eza 0.23.5](https://github.com/eza-community/eza) lists files with colors, icons and Git
  status. It is available on Windows x64 and Linux, because eza publishes no other builds.
- [direnv 2.38.2](https://github.com/direnv/direnv) loads and unloads environment variables
  per directory. It needs its hook in your shell profile, for example
  `direnv hook pwsh | Out-String | Invoke-Expression` in PowerShell; see
  [direnv's hook guide](https://direnv.net/docs/hook.html) for the others.

More tool plugins, such as Starship, Oh My Posh, zoxide, fzf and bat, are not part of Blitz.
Install one under **Settings → Plugins** from its repository. Its settings then appear under
its row, and plugins that hook a prompt or key bindings do so in PowerShell, Nushell and
Xonsh. **Plugins folder**, beside the Installed plugins heading, opens the folder installed
plugins live in, where you can also place a plugin folder by hand.

## Search and links

Press **Ctrl+F** (**Cmd+F** on macOS) to search terminal output. Use the scope dropdown
to switch between output and tab titles.
Output search starts at the newest match. It searches each displayed row separately, including
scrollback. An exclamation mark indicates an invalid or overly complex expression.
The two scopes remember separate queries in memory.

Click an HTTP or HTTPS address, a file name or a path to open it in its default application.
Folders open in the file manager. A link is underlined under the pointer, and files only when
they exist. Programs and scripts, such as `.exe`, `.bat` and `.py` files, are revealed in the
file manager and never run. Drag from a link to select its text. Relative paths use the shell's
reported directory or its launch folder, and `~/` is your home folder. Compiler locations like
`src/main.rs:12:3` open the file. Detection uses a single visible word on one row.

Drop files or folders from a file manager onto a pane to type their paths there, quoted for
its shell. Nothing runs until you press Enter. Windows does not let a window running as
administrator accept drops from one that is not.

The wheel scrolls history. A full-screen program that supports the mouse receives the wheel
instead, and one that does not, such as `less`, receives arrow keys. Clicks and pointer movement
reach such a program too; hold Shift to select text instead.

A hyperlink a program prints (OSC 8) opens only if it is a web or mail address or a file on this
computer. Network paths are not followed.

## Images and the clipboard

Programs can show images with the iTerm2 inline image protocol or Sixel, and yazi previews files
this way. Kitty graphics work too, except its Unicode placeholder images. Blitz names itself
iTerm2 compatible when asked, which is how yazi chooses that protocol.

On Windows, shells run in the OpenConsole shipped with Blitz. Without its `conpty.dll` and
`OpenConsole.exe` beside `blitz-server`, Blitz uses the ConPTY built into Windows, which passes on
only iTerm2 images and no clipboard reads. OpenConsole counts every Sixel row as 20 pixels, so
Blitz shrinks a Sixel image where its cells are shorter than that.

Programs such as tmux or Neovim can copy to the clipboard with OSC 52. Reading it is off unless
you set `terminal.clipboard_read`.

## Keyboard shortcuts

| Input | Action |
| --- | --- |
| Ctrl+Shift+P (Cmd+Shift+P on macOS) | Open or close the Command Bar. When History is enabled, Tab cycles between commands, command history and directory history. |
| Ctrl+Shift+I (Cmd+I on macOS) | Open or close Ask AI, if a source is chosen in Settings |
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
| Click a link | Open the address, file or folder |
| Shift+PageUp, Shift+PageDown, wheel | Scroll history; full-screen programs receive the wheel |

On macOS, Cmd replaces Ctrl+Shift, and panes use iTerm's keys: Cmd+D and Cmd+Shift+D split,
Cmd+Option+Arrow focuses, Cmd+Option+Shift+Arrow moves a divider and Cmd+Shift+Enter
maximizes. Alt+Arrow and Alt+Shift+Arrow reach the shell unless a split is on screen.
`BLITZ_REDUCED_MOTION=1` turns animation off.

## Command Bar

Open **Command Bar** from the new-tab dropdown or press **Ctrl+Shift+P** (**Cmd+Shift+P**
on macOS). Type a few letters, such as **ntb** for **New tab**. Use **Up** and **Down**
to move, then **Enter** or a click to choose. **Escape** clears the search first and closes
the bar when the field is empty.

In a terminal, when **History** (`terminal.history`) is enabled in Settings, press **Tab**
(or **Shift+Tab** backwards) or click the mode switcher in the footer to cycle between
**Commands**, **Command history**, and **Directory history**. The query stays in place.
Choosing a command pastes it at the cursor without pressing Enter. Choosing a directory
inserts a shell-appropriate `cd` command at the cursor without pressing Enter. Use this at a
shell prompt. The foreground program receives the text just like an ordinary paste. When
**History** is turned off, the Command Bar stays on commands only and Blitz stops recording
visited directories.

Command history reads the usual PSReadLine, Bash and Zsh files and the private PowerShell and
Nushell text histories on demand. Other sessions using the same profile may contribute entries.
Shells that save on exit may omit recent commands. Custom paths, SQLite history and
administrator tabs are unsupported. Search covers up to 500 distinct recent lines from the last
512 KiB, with the newest 40 matches shown.

Directory history remembers up to 500 distinct folders reported by non-elevated shells in
`directories.json` under the Blitz data directory, newest first.

Plugins can add their own searches to the Command Bar as WebAssembly modules: Blitz calls
the module's `blitz_bar_search` export with the typed query and shows the hits it reports;
what a hit means is the plugin's own logic. The Everything plugin is the first such plugin:
install it under **Settings → Plugins**, grant its **Local IPC** permission there, and
**Search with Everything** joins the commands list whenever a terminal tab is active.
Choosing it switches the bar to Everything search, which asks the running Everything
instance as you type and lists every matching file and folder in Everything's order.
Choosing a file inserts an `open` command for its full path, and a folder a
shell-appropriate `cd` command, at the cursor without pressing Enter — the same insertion
as directory history. Tab returns to Commands. Everything must be running; if it is
elevated ("Run as administrator") while Blitz is not, Windows blocks the search and the
results come back empty.

## Ask AI

Ask AI turns a description into a command, or explains output you select. It is off by default.
While off, it is hidden and sends nothing. Choose a source under **Settings > AI**:

- **Built-in** runs Nanbeige4.3 3B, a small reasoning model, on this computer. Nothing leaves
  it. Blitz downloads the model (3.7 GB) and a private llama.cpp server once, in the
  background, as soon as you stop typing for a few seconds. It uses your graphics card where a
  driver supports Vulkan, or Metal on a Mac, and the processor otherwise. Intel Macs are not
  supported. The first answer waits for the download, whose progress shows in the tab bar. The
  model thinks briefly before answering, which takes a few seconds on a recent graphics card.
- **Local** uses any server with an OpenAI-compatible API. The address defaults to Ollama's,
  `http://localhost:11434/v1`. LM Studio uses port 1234 and llama.cpp 8080.
- **OpenRouter** needs an API key. Blitz keeps it in your system's credential store, never in
  `settings.toml`.

Choose a model from the list. The search takes parts of a name in any order, such as
`sonnet claude` or `gpt4o`.

Open the panel in any of these ways:

- Select output and click the mark beside the selection.
- Right-click the terminal and choose **Ask AI**.
- Open the Command Bar and choose **Ask AI**, or type a question that matches no command.
- Press Ctrl+Shift+I, or Cmd+I on macOS.

Press Enter to ask and Enter again to insert the command at the prompt. Blitz never runs it.
Type over the question to refine the answer. Esc closes the panel, and nothing is kept.

Each question sends its text, your operating system and shell names, the folder the shell
last reported (see [sessions](#sessions-and-history)), the line already typed at the prompt, and the
selection if one is attached. The panel shows the typed line and the
selection first, and you can remove the selection. Check commands before you run them, because
models make mistakes.

Blitz reads the typed line from the screen, so this works in any shell and over SSH. When it
cannot tell what is typed, for example after you move the cursor within the line, it offers
**Copy** instead of **Insert**. Answers with several lines are also copy only.

## WebAssembly plugins

Blitz bundles **Snake** and **SQLite Browser**. Both are off by default. Turn either one on
in **Settings → Plugins** to add it to the new-tab menu. Plugin tabs restore with the rest
of the window layout and keep their state in a private folder under the Blitz data directory
(`plugin-data/<plugin-id>`). Each plugin can store up to 16 MiB across 256 files. If an
existing folder exceeds either limit, Blitz leaves its files in place. Plugins can still
replace a file with one of equal or smaller size until usage falls within both limits.

**SQLite Browser** reads SQLite 3 files directly, without `sqlite3`. Open it from the new-tab
menu, press **o** or click **[ Open database ]**, and choose a `.db` file up to 8 MiB. Click or
use the arrow keys to choose a table, **Tab** to focus the SQL bar, and type a query. Supported
read-only statements are `SELECT *`, a column list, or `count(*)`, with optional `WHERE`
(`=`, `!=`, `<>`, `<`, `<=`, `>`, `>=`, `LIKE`, `IS NULL`, `IS NOT NULL`), `ORDER BY`, `LIMIT`
and `OFFSET`. **Enter** runs the query, **Escape** clears a result, the wheel scrolls rows, and
**Ctrl+C** copies the selected cell. The last opened database is kept in the plugin's private
storage and reopens when the tab returns.

A database to try ships in
[`plugins/blitz.sqlite-browser/sample.db`](../plugins/blitz.sqlite-browser/sample.db). The plugin
requests `custom_tabs`, `keyboard_input`, `mouse_input` and `filesystem`; an installed copy stays
inactive until you grant them in **Settings → Plugins**. The executable plugin API provides a
theme-aware character grid with bold, italic and underline style bits, Unicode text and paste
callbacks, extended keys, pointer clicks and wheel events, clipboard copy, plugin-private file
storage, and a native file picker. Terminal read/write and network calls remain reserved.

## Settings

On a fresh profile, onboarding opens before the first shell. Choose a language on the welcome
page, then **Get started**, or **Use the defaults** to begin right away with Nushell, Blitz
Dark and Ask AI off. The pages that follow choose:

1. the shell, each with a sentence on what sets it apart;
2. the theme, terminal font and font size, with a preview; a font downloads once chosen;
3. history and clipboard permissions;
4. optional AI help, which starts off.

Press **Enter** to move on with what is chosen, **Tab** to reach the choices, and **Back** to
revisit them. The welcome art holds still with reduced motion.

**Finish** prepares the selected shell, fonts and any built-in AI model, showing a few
shortcuts meanwhile. The first terminal opens with your chosen shell once preparation
succeeds. If a download fails, retry with **Finish** or go back and change the choice.
Closing the window during setup leaves it pending for the next launch.

Every onboarding choice can be changed later in Settings.
Press **Ctrl+,** (**Cmd+,** on macOS) or choose **Settings** from the new-tab menu.
Switch categories using the tabs below the heading. With the category strip focused,
**Left** and **Right** switch tabs. In narrow panes, choose a category from the dropdown.

Start typing to search Appearance, Text and Terminal by name, description or TOML key. **Ctrl+F**
(**Cmd+F** on macOS) focuses search. **Escape** clears the search and returns to the previous
category. Press **Tab** to move between controls and **Enter** to edit or choose a value.
Use **Up** and **Down** to step numeric values. **Enter** commits a field and **Escape**
cancels the edit. Changed settings have a **Reset** button.

The font menu stays open as you pick fonts. Open **Type tester** at its bottom to try the
chosen font on text you type. **Enter** starts a new line and **Escape** or **Tab** returns to
the font search.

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
**Claude Code Dark**, **Claude Code Light**, **Claude Code Dark Daltonized**,
**Claude Code Light Daltonized**, **DeepSeek Harness Dark**, **DeepSeek Harness Light**,
**Mistral Vibe Dark**, **Mistral Vibe Light**,
**Neovim Tokyo Night**, **Neovim Tokyo Night Storm**, **Neovim Tokyo Night Day**,
**Vim Desert**, **Vim Elflord**, **Vim Peachpuff**, **Vim Murphy**,
**Zed One Dark**, **Zed One Light**, **Zed Ayu Dark**, **Zed Ayu Light**, **Zed Ayu Mirage**,
**Zed Gruvbox Dark**, **Zed Gruvbox Dark Hard**, **Zed Gruvbox Dark Soft**,
**Zed Gruvbox Light**, **Zed Gruvbox Light Hard**, **Zed Gruvbox Light Soft**,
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
manifests. See [Blitz Sounds](../plugins/blitz.sounds/plugin.toml) for the format.

**Glass** is off by default. Turn it on for native blur and a translucent background
that adjusts to keep your theme readable. Support depends on the desktop compositor
and system transparency preferences. Remove obsolete `ui.glass_opacity` and
`ui.glass_blur` entries from existing files to avoid unknown-setting warnings.

**Smooth typing** glides the cursor and fades in typed characters. `ui.smooth_typing` is
`"subtle"` by default. `"strong"` lasts longer and also glides across rows and long distances,
and `"off"` disables it. **Smooth scrolling** glides through the scrollback with the same three
levels in `ui.smooth_scrolling`. New output still appears at once, and full-screen programs
scroll themselves. **Reduce motion** disables both. Older files with `smooth_typing = true` or
`false` keep working as `"subtle"` or `"off"`.

Geist and Geist Mono are bundled. Blitz uses installed families first and downloads missing
plugin fonts on demand. The catalog includes JetBrains Mono, Cascadia Mono, Zed Mono,
Iosevka, IBM Plex Mono, Fira Code and Symbols Nerd Font Mono. The last supplies the Nerd Font
icons that prompt themes such as Oh My Posh and Starship draw, and is the default
`terminal.font_fallbacks`, so it downloads once on first launch. Geist Mono itself
needs no download. Set `font_fallbacks = []` to turn fallbacks off.

Full-screen programs that fill the window with their own background show the theme's background
instead, and keep their other colors. A light program in a dark theme, or the reverse, is left
alone so its text stays readable. Set `terminal.program_background = true` to always show the
program's own background.

Terminal text smoothing changes as you save. The default `"subpixel"` uses RGB smoothing on
supported displays and falls back to grayscale elsewhere. Choose `"grayscale"` for neutral
edges without color fringing. Tabs and menus follow the system setting.

A new PowerShell, Nushell or Xonsh tab opens with a banner: the logo, the Blitz and shell
versions and a tip, a different one in each tab. Set `banner = false` under `[terminal]` to
hide it.

By default (`terminal.open_command = true`), new tabs provide an `open <file>` command across
shells that opens files, folders and URLs in their default application. Set `open_command = false`
under `[terminal]` to disable it (and restore Nushell's built-in `open`).

By default (`terminal.mkdir_cd = true`), new tabs adapt `mkdir <dir>` in PowerShell, Nushell
and Xonsh to change into the created directory immediately and print a muted note naming the
setting. Multiple arguments or flags run `mkdir` unchanged. Set `mkdir_cd = false` under
`[terminal]` to disable it.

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
