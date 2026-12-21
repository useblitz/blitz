# Architecture and performance

The tab model, a native window with tabs, and sessions in a separate session server are
implemented. The diagram shows the boundaries.

```mermaid
flowchart LR
    UI[GPUI frontend] --> Model[Window and pane model]
    UI <-->|Versioned local IPC| Server[Tokio session server]
    Server --> Engine[Ghostty VT]
    Server <--> PTY[ConPTY or Unix PTY]
    PTY <--> Shell[Managed shell]
```

The frontend owns windows, focus, selection, and view layout. A tab ID survives reordering
and cross-window transfers. Dragging a tab out of a window opens a new one at the pointer;
dropping it on another Blitz window attaches the same server session on that window's client
connection before the source detaches, so the shell keeps running. Panes are tabs. `blitz_core::Panes` groups tabs shown together into
a binary tree of splits. It handles splitting, removal, maximizing, divider dragging with
pixel minimums, balancing, nudging, and geometric focus with a most-recently-used
tie-break. It has no GPUI dependency and is unit-tested. The frontend keeps a split's tabs
contiguous in the strip and gives each pane its own grid size. While a divider is held,
panes do not resize their sessions. They resize once on release, so shells reflow only once.
The tab model and frame updates are the same for every pane. The server owns the PTY, process, scrollback, and terminal state.
Detaching a view and terminating a session are distinct operations. A settings tab needs no
terminal session. See [ADR 0001](decisions/0001-session-boundary.md).

Keep Ghostty handles on their owning thread. Process terminal replies even with no attached
view. Account for both cursor positions, styles, graphemes, and cell widths. Isolate elevated
sessions. Before PTY output reaches Ghostty, `blitz-terminal` rewrites the `OSC 133;A` and
`OSC 133;N` prompt markers to `133;P`, so shells such as Nushell that redraw their prompt with
them on every keystroke do not scroll the bottom row. The loopback benchmark transport was for
synthetic data only.

An inline image is marked in Ghostty's grid: a Sixel or iTerm2 image writes blank cells tagged
with a private OSC 8 link, so erasing, overwriting, scrolling and the alternate screen treat it
like text. Each snapshot places the images from the tagged cells still there, clipped to them.
Kitty images use Ghostty's own placements. Pixels are shared with the frame by reference, and the
server sends each image once per attachment, ahead of the first frame that places it.

On Windows `portable-pty` uses a `conpty.dll` found beside the server over the one in the system.
`scripts/conpty.ps1` fetches the pinned pair, `conpty.dll` and `OpenConsole.exe`, which releases
and `just` builds ship. A server that keeps running across an update still holds its old DLL, so
a new pair raises the protocol `VERSION`. OpenConsole reads Sixel itself to follow the cursor,
assuming cells 20 pixels tall, and passes the image on. Blitz places Sixel images by the same
rule, or later output would land on other rows than OpenConsole expects.

## Local diagnostics

`blitz-diagnostics` accepts typed events and pipeline stages. This deliberately excludes
free-form tracing fields and dependencies' messages from the file sink. Map failures to
fixed categories at the source. Never pass an error message, launch data, terminal content
or a user-supplied identifier. The correlation tag is the low 32 bits of the client's random
session ID. Collisions are possible, so use the time window as well.

Each process queues events without waiting for disk. A worker owns the JSON Lines journal,
rotation and cleanup. The queue holds 1,024 messages. Overload drops diagnostics and reports
the number lost. An unavailable directory or failed write disables the sink for that run.
Shutdown waits at most 250 ms, so abrupt exits may omit the last records. The elevated
server never opens a journal. Its frontend can still report client-side events.

Activity mode records the set of observed stages per session every five seconds. The
worker discards repetition and ordering within each interval. Empty intervals emit nothing.
The PTY writer can also send terminal protocol replies, and a frame may reflect a resize
or input echo. Treat the stages as evidence of activity, not command execution or a
one-to-one trace. See the [troubleshooting guide](guide.md#troubleshooting-a-stalled-session).

## Session server

`blitz-server` is a per-user background process. The frontend starts it from beside its own
executable when none answers. The server owns every PTY, shell and Ghostty terminal
(`blitz-terminal`) on a single-threaded Tokio runtime. The frontend links only `blitz-ipc`
and `blitz-core`, so no Ghostty type reaches GPUI. The client runs its own small runtime on a
thread and hands the UI plain channels.

- **Endpoint.** A named pipe that refuses remote clients on Windows, or a Unix socket in a
  0700 directory elsewhere. The folder is `%LOCALAPPDATA%\Blitz\server`,
  `$XDG_RUNTIME_DIR/blitz`, or a per-user temporary folder, unless `BLITZ_SERVER_DIR` is set.
  The first pipe instance or a live socket makes a second server exit at once.
- **Administrator shells.** On Windows a second server listens on `<endpoint>-elevated`, also
  through a named pipe, started with a UAC prompt and serving only the frontend process that
  started it. Its pipe is labelled Medium integrity, admits only the launching user's SID,
  mixes a random per-process value into its name, and leaves when its last connection closes.
  Elsewhere the tab runs `sudo` or `doas`
  in front of the shell. See [ADR 0002](decisions/0002-elevated-sessions.md).
- **Authentication.** Each server run writes a fresh 256-bit token to the folder after binding.
  A client must present it in its first message. A wrong token gets no answer.
- **Protocol.** Little-endian length-prefixed JSON, at most 64 MiB a message. Frames and runs
  leave out fields that hold their default, and bytes travel as base64. The first message,
  `Hello`, carries the protocol version and never changes shape. The server refuses other
  versions with a message the frontend shows in the tab.
- **Sessions.** Clients choose random 64-bit IDs. Attaching sends a full frame, then only the
  rows that changed. Frames share unchanged rows, so copying one costs a reference count per
  row. A connection is ordered and lossless, so updates cannot go missing; a new attachment
  starts over with a full frame. One update per session is in flight on a connection, and
  frames a slow client has not taken are replaced, not queued. A terminal produces a frame at
  once after a quiet moment and at most every 8 ms under a flood of output.
- **Terminal queues.** Output and control messages share FIFO ordering with separate capacity
  limits. The PTY reader waits for output capacity. The parser never waits on the PTY writer.
  The writer batches keystrokes in order with up to 8 MiB pending. If that buffer fills,
  the worker rejects further writes and records `InputRejected` for user input. The shell
  stays alive. Snapshots reuse clean rows and cached search spans. Searches with up to
  4096 matches reuse positions until the terminal contents or dimensions change.
- **Client backpressure.** Each live session reserves one slot in the 256-event client queue
  for closing or detaching. The client limits outstanding exports and text reads to 64 per
  connection. Excess requests return a closed receiver so input can continue.
- **Lifetime.** A dropped connection detaches its sessions, which keep running. Closing a tab
  or the window closes them; the frontend waits up to half a second for the server to hear it.
  A frontend that starts while unattached sessions exist, as after a crash, shows them as
  tabs. A shell that exits with nobody attached is forgotten. The server exits two seconds
  after it has neither sessions nor clients, or ten seconds after starting if nobody connects.
- **Export.** `Export` asks for a session's scrollback and screen as VT text with styles,
  unwrapped and capped at 8 MiB of the newest lines, plus the folder from OSC 7 or OSC 9;9
  when it is on
  this host. A full-screen program is switched off the alternate screen to reach the history,
  so a frontend exports only sessions it is about to close. `Spawn` may carry such history,
  which the new terminal replays with a muted "Restored session" line before the shell
  starts. ConPTY is created to inherit the cursor, so the shell continues below it.

The frontend keeps its workspace in a `workspace` folder inside the data folder, which is
`BLITZ_DATA_DIR` or `Blitz` in the local application data folder. `layout.json` holds every
window's tabs, names, pins, order, splits, the focused tab and each tab's session ID and
launch, and is rewritten off the UI thread whenever any window changes, so a crash keeps it
and one window never overwrites another. A start reattaches the unattached sessions it names, starts new
shells for the rest, and opens one window per saved layout. Closing a window exports every
tab first: folders go into its layout, and with `terminal.restore_history` on, the output
goes into `history.bin`, sealed with ChaCha20-Poly1305 under a fresh random key per save.
The key lives in the OS credential store through `keyring`, per workspace folder. The next
start decrypts, then deletes both file and key. A tampered file, a missing key or no
credential store means no history, never plaintext. With the setting off, the file and key
are deleted. The server is not kept alive for this.

Known gaps: a second Blitz process starts fresh when the first process has live sessions
attached. A maximized pane and the divider being dragged during a crash are not saved.
Shells inherit the environment of the frontend that started the server. A server from an older
build keeps running until its sessions end, and a frontend with a different protocol version
cannot use it until then. A running server locks its executable, so rebuilding `blitz-server`
needs every Blitz window closed.

A full 200 by 50 frame with ten styled runs a row is 29 KB of JSON and takes about 24 µs to
encode and 115 µs to decode (`cargo test --release -p blitz-ipc --test wire_perf -- --ignored
--nocapture`, i5-13500). MessagePack was 21 KB, 10 µs and 77 µs. That saves too little to
carry a second encoding after the JSON handshake, so measure again before changing it.

Shells come from declarative plugins (`blitz-plugins`). A plugin is a directory with a
`plugin.toml` and the files it names, like `plugins/blitz.nushell`. Its `[compatibility]`
table is required and lists the operating systems, and optionally architectures, it supports.
Each shell may narrow that list but never widen it. Unknown keys and platform names are errors.
An incompatible plugin contributes nothing. Explicit system integrations use `program` candidates
(absolute paths, `${VAR}` expansions, or names on `PATH`) and are hidden if none resolve.
A shell's logo is an SVG or PNG inside the plugin, with its license notice beside it. An
optional one-sentence `description` says what sets the shell apart; onboarding shows it under
the name. A new profile starts with `blitz.nushell/nu`. The bundled
plugins are compiled in. A tab keeps the `Launch` it started with, so duplicating or reopening
it runs the same shell. Administrator tabs keep their shell but not the elevated server, so
duplicating one, splitting it or restarting Blitz starts an ordinary shell.

### Managed shells

New shell plugins declare one `[[contributes.shells.packages]]` per OS and architecture.
Blitz lists matching packages even on a clean machine. Each entry supplies an HTTPS ZIP,
tar.gz or tgz URL, the archive SHA-256, the exact executable member and its SHA-256. Verify release
checksums against upstream before recording pins. Managed and system sources are mutually
exclusive. The shell ID supplies the local file name, with `.exe` on Windows.

On launch the frontend prepares the package on a background worker. `blitz-fetch` verifies
the archive before parsing it and the executable before publishing it atomically under
`downloads/<plugin>/<shell>/<sha256>/`. Concurrent installers lock that directory and recheck
the cache. A valid cached binary needs no network. Opening a new tab retries a failed setup.
Closing a pending tab prevents a late launch. Only the resolved launch goes to the server.
Ordinary downloads share one process-wide HTTP connection pool, so files from the same host
reuse a connection. Cancellable downloads cannot use it, because cancelling a signal shuts
down the agents attached to it and must never close the shared pool. Each cancellation
scope instead owns an agent created on first use, so every download under one install (its
archive and each runtime layer) reuses that scope's connections. A child scope, such as one
batch of layers, shares its parent's pool: cancelling the child shuts the pool down to
interrupt the batch, but does not cancel the parent, whose next download creates a fresh
pool. Cancelling a scope refuses any later download under it. Large downloads keep their
own agents, because their body timeouts differ.

For a portable distribution, `runtime_sha256` pins the whole installation. The frontend
stages regular files in a temporary directory, checks the executable and the complete tree,
then publishes the directory under its digest. Every launch checks the tree again. To
generate a runtime pin, unpack the verified upstream archive into a clean directory and run
`cargo run -p blitz-fetch --example pin -- --runtime DIRECTORY`, or let
`--runtime-archive URL` download and unpack it the way Blitz does. The digest covers sorted
slash-separated file names, lengths and contents. Without a runtime pin a shell's program must
be at the archive root; with one it may sit in a folder. Links inside a tar.gz become copies of
the files they name, and may not leave the archive. Runtimes are unpacked as they are named, so
one with names that differ only in case, like CPython's Linux terminfo, needs a case-sensitive
file system.

A portable runtime may add `[[contributes.shells.layers]]`: further HTTPS archives, such as
Python wheels (`.whl` unpacks as ZIP), each pinned by SHA-256 and unpacked into the relative
folder `into`. Layers download up to four at a time; the first failure cancels the rest and
nothing is published unless every layer verified. Members read out of a remote archive use
8 MiB range blocks, with only the two most recently used blocks kept in memory. An `entry`
names a copy of the member that Blitz creates inside the runtime, such as `python/xonsh.exe`,
so a shell run by a general interpreter still has its own program
name for titles, quoting and Ask AI. The runtime pin covers the layers and the entry. Pass
`--layer URL FOLDER` and `--entry MEMBER ENTRY` after `--runtime-archive` to pin such a runtime.
Xonsh runs this way: python-build-standalone with the xonsh, prompt_toolkit, Pygments and
wcwidth wheels under `site`, started isolated (`-I`) by a short bootstrap that adds `site` to
the import path, keeps bytecode in the profile and points xonsh's config and data directories
at the profile. On Windows it reports the directory with OSC 9;9, because xonsh's OSC 7 lacks
the slash before the drive letter.

Blitz expands a standalone `${profile}` argument or environment value to
`profiles/<plugin>/<shell>` under the
same data root. This directory survives version changes and cache removal. Nushell uses
`--config-home` to isolate its config, environment file, history and plugin registry.
PowerShell uses a private startup script and history file via `BLITZ_SHELL_PROFILE`.
The private profile provides no process sandbox.

When `terminal.open_command` is enabled (the default), Blitz prepares a `bin/` directory under
the same data root on Windows (`open.cmd` and a POSIX `open` wrapper for Git Bash) and Linux
(`open` delegating to `xdg-open` or `gio open`), and prepends it to `PATH` for new tabs. macOS
already ships `/usr/bin/open`. For interactive Nushell launches on every platform, Blitz passes
`-e` to forward `open` to `^open` so Nushell's file-reading built-in does not shadow it.

### Tools

A plugin may contribute `[[contributes.tools]]`, command-line programs that every new tab finds
on `PATH`, whatever its shell. Each tool lists packages per OS and architecture like a managed
shell: either an archive with a member, or, without `member` and `archive_sha256`, a program
downloaded as it is and pinned by `sha256`. A plain tool installs to
`downloads/<plugin>/<tool>/<sha256>/<tool>[.exe]`. A tool package may instead carry a
`runtime_sha256`, like a portable shell: the archive's whole tree is then installed and verified
under the tree pin at `downloads/<plugin>/<tool>/<runtime_sha256>/`, with the program at its
`member` path inside the tree, which may sit in a folder (`entry` and layers stay shell-only).
That suits a program that runs helper scripts beside it: only the program's own folder goes
on `PATH`, so the helpers it finds relative to itself stay off `PATH`. Compute the tree pin
with `cargo run -p blitz-fetch --example pin -- --runtime-archive URL` on the verified
archive. Tool plugins are opt-in. Once enabled, each window verifies or downloads them on a
background worker at startup and before opening a tab, and a launch prepends the folders of
installed tools to `PATH`. Tabs opened before a download finishes start without that tool. A
failed setup is reported in Settings and retried with the next tab.

A plugin that contributes tools (or any plugin) may also declare user settings and shell
startup snippets. A setting is a `[[contributes.settings]]` table with a snake-case `key`
(unique in the plugin), a `name` label, an optional one-line `description`, a `kind` of
`toggle`, `choice` or `text`, and a string `default` (`"true"`/`"false"` for a toggle, one
of the choices for a choice). A choice lists `choices` of `{ value, label }` pairs; toggles
and text must not. Any setting may name an `env` variable exported to new tabs while the
plugin is on: a toggle exports `env_on` (default `"1"`) while on and `env_off` while off,
where an empty or missing off value leaves the variable unset; a choice or text exports its
value, and an empty value leaves it unset. A choice with an empty value, such as bat's "bat's
own setting", therefore lets the tool's own config file decide. `env` must be a valid variable name, and `env_on`/`env_off`
are toggle-only and need an `env`. Settings appear in Settings > Plugins under the
plugin's expandable row, after its permissions, as the same switch, checked choice menu
and inline text edit the other settings rows use, with a Reset beside a value away from
its default. A plugin with settings appears in that list even without tools or tabs.
Values live in `prefs.json` as `plugin_settings` (plugin id, then key, then string);
storing the default removes the entry, unknown keys are ignored, and a stored choice
outside its list falls back to the default. Changes apply to new tabs.

A `[[contributes.shell_init]]` table hooks a snippet into startup: `shells` names Blitz
shell ids such as `blitz.powershell/pwsh`, `script` is the snippet in that shell's
language, and an optional `when` names a toggle setting of the same plugin that must be
on. Placeholders in `script` expand at launch: `${tool:<id>}` becomes the absolute path
of that tool's installed program (quoting it safely for the shell is the plugin author's
job) and `${setting:<key>}` becomes the setting's current value; either may be qualified
as `<plugin-id>/<id>` for another plugin. Parse-time validation rejects unknown kinds,
duplicate keys, a choice default outside its choices, choices on a non-choice, invalid
env names, a `when` naming an unknown or non-toggle setting, and placeholders naming
unknown tools or settings of the same plugin. At launch, for every switched-on plugin
whose tools are installed, Blitz exports the setting variables, collects the snippets
for the shell being launched in plugin order (skipping a snippet whose tool is not
installed yet), and writes their concatenation to `blitz-init.<ext>` in that shell's
profile folder, rewriting it only when the content changes, and sets `BLITZ_SHELL_INIT`
to it; with no snippets the file is removed and the variable left unset. The write is
done synchronously on the launch path because the environment must name the file before
the shell starts; it is one small file, read, compared and written only on change.

The optional, separately installed `blitz.fzf` plugin shows the composition two settings need when neither can
claim the variable alone: its `layout` and `height` choices have no `env`, and its
snippets compose `FZF_DEFAULT_OPTS` from them only when the user has set neither
`FZF_DEFAULT_OPTS` nor `FZF_DEFAULT_OPTS_FILE` (and never at the defaults, so the
environment stays untouched). Its `default_command` text does export
`FZF_DEFAULT_COMMAND`, because it is the whole variable and empty text leaves it unset.

Each shell declares whether it takes snippets with `init = "<ext>"` on its
`[[contributes.shells]]` entry and sources the file in its own startup:

- PowerShell 7 and Windows PowerShell 5.1 dot-source `$env:BLITZ_SHELL_INIT` after the
  user profile and before `$__BlitzPrompt = ${function:prompt}`, so Blitz's OSC 9;9
  wrapper still wraps a prompt the snippets installed, such as Starship's.
- Nushell runs an interactive `-e` after `--config-home` has loaded the user's own
  `config.nu` and `env.nu`. Nushell's `source` only accepts a parse-time constant, so the
  command builds the path from `$nu.default-config-dir`, which `--config-home` sets to the
  profile, and sources `null`, which does nothing, when the file is absent. This keeps the
  user's config working untouched (unlike a replacement `--config` file) and needs no XDG
  redirection for vendor autoload dirs.
  The `open` forwarding definition is appended to this same `-e` command.
- Xonsh's bootstrap is plain Python and cannot run Xonsh syntax, so it copies the file
  into `rc.d` in the profile, which Xonsh sources in Xonsh mode after `rc.xsh`, and
  removes the copy once no snippet names a file.
- Command Prompt declares no `init`: it has no sourced startup file Blitz can hook, so
  snippets never apply there, though its tools still land on `PATH` and its setting
  variables are still exported.

The optional Starship plugin, installed separately, uses both settings and snippets: a prompt
toggle gates its PowerShell, Nushell and Xonsh snippets, a text setting exports
`STARSHIP_CONFIG`, and a choice exports `STARSHIP_LOG`. Its Xonsh snippet calls the program
through a subprocess argument list instead of Starship's documented `execx` form, whose
generated init embeds a quoted Windows path that Xonsh cannot parse at `@(status)`.

### Tool rulesets

Bundled rulesets give common tools faster network behavior in every new tab. One small
declarative file per tool lives in the top-level `rulesets/` directory (see its README for
the format) and is compiled into Blitz with `include_str!`, like the plugin manifests.
`blitz_plugins::rulesets` parses them, and `Blitz::spawn_launch` applies them next to the
plugin tools when `terminal.tool_rulesets` is on (the default). The module knows nothing
of GPUI or settings, so session ownership stays independent of the frontend.

A ruleset may only change speed or resilience, never results. Each entry cites the tool's
current official documentation and states why it is non-breaking, and both are required
fields. A variable is set only when neither the launch environment nor the inherited
process environment already sets it (names compare case-insensitively on Windows), so a
user's own choice always wins. Suppressed security output, stale data, config-file
shadowing (such as `XDG_CONFIG_HOME`), daemons and writes into user repositories fail
this policy; for example there is deliberately no Homebrew auto-update suppression and
npm audit stays on. Git has no environment variable for its settings, so its entry is
appended through `GIT_CONFIG_COUNT` / `GIT_CONFIG_KEY_<n>` / `GIT_CONFIG_VALUE_<n>` after
any pairs already present; an unparsable existing count leaves Git untouched. Environment
variables are inert unless the tool runs, which is how a ruleset applies only when its
tool is in use, so no `PATH` lookup is needed on the UI thread.

### Ask AI

`blitz-ai` speaks the OpenAI-compatible protocol and knows nothing of GPUI or settings. The
frontend calls it on a background worker, only after a submitted question or when the model list
is opened. It follows no redirects and sends a key only over HTTPS. Answers are stripped of control
and bidirectional characters, so a command is what it looks like. Questions, answers and keys are
never logged.

`blitz-ui/src/line.rs` finds the typed line without shell integration. The first key after Enter
arrives with the cursor right behind the prompt, so its column and text locate the line later, even
after a redraw. Keys that may move the cursor into the line make it unknown until the next Enter.
Before inserting, the frontend checks that the line is unchanged. To replace it, it sends
Backspaces and pastes only once the screen shows an empty prompt. Otherwise it offers the clipboard.

### Built-in models

A plugin contributes `[[contributes.runtimes]]`, a program that serves models over the
OpenAI-compatible API, and `[[contributes.models]]`, a GGUF file pinned by URL revision,
SHA-256 and size, with the runtime it needs and arguments that tune it. Runtime packages are
portable runtimes with a required `runtime_sha256`, installed like managed shells under
`downloads/<plugin>/<runtime>/<sha256>/`. The member may sit in a folder of the archive. The
model goes to `downloads/<plugin>/<file>`, fetched in 64 MB segments with up to four ranged
requests in flight and written at their offsets into a preallocated `.partial` file. A
`.partial.segments` sidecar records each segment only once its bytes are written and synced,
so an interruption resumes from the completed segments; a `.partial` left by an older version
resumes from its contiguous prefix. A server that answers a range request with the whole file
falls the download back to one sequential stream. The completed file is hashed in order before
it is published, and a `.verified` stamp of pin, size and modification time spares hashing
gigabytes on every start. [ADR 0003](decisions/0003-built-in-model-runtime.md) explains why the
runtime is llama.cpp's `llama-server`. Stopping the built-in model cancels active model
transfers, runtime downloads, installer lock waits and server startup. Partial model downloads
remain available for resumption. Local hashing and atomic runtime publication can still finish
before cancellation takes effect.
Dismissing a question cancels its own HTTP request independently of model polling.

`blitz-ai::local` owns the server process and knows nothing of GPUI or plugins: it binds
127.0.0.1 at a free port, passes a random key in `LLAMA_API_KEY`, waits until the model answers
and kills the process when dropped. On Windows a job object ends the server with Blitz. The
server's log stays in memory and only its last lines appear, when it fails to start.

`blitz-ui/src/builtin.rs` is a GPUI global shared by every window. With `ai.mode = "builtin"`,
each window checks once a second whether nobody has typed for five seconds and then starts
preparation on a dedicated thread: runtime, model, server. A question starts it at once and the
ribbon's download indicator (`ui/download.rs`) shows the download with its progress, as it
does for fonts and managed shells, and the panel says when the model starts. Choosing another
source stops the server and frees its memory. A failed preparation is retried by the next question.

### Updates

A release is GitHub release `v<version>`, built by the
[release workflow](../.github/workflows/release.yml) once CI passes on a commit whose workspace
version has no release yet. It holds one archive per platform, with `blitz` and `blitz-server`
at its root, `SHA256SUMS`, and `release.json`:

```json
{
  "version": "0.2.0",
  "protocol": 4,
  "assets": {
    "windows-x86_64": { "url": "https://github.com/useblitz/blitz/releases/download/v0.2.0/blitz-0.2.0-windows-x86_64.zip", "sha256": "…", "size": 31457280 }
  }
}
```

`blitz-ui/src/update.rs` is a GPUI global like the built-in model. Thirty seconds after start
and every six hours, with `ui.auto_update` on, a thread reads the latest release's manifest.
**Check for updates** in the Blitz menu or on the Updates settings page starts the same check
now, whatever the schedule or the setting say, through the one `start` guard that refuses a
second concurrent check and a staged update; the page reads the resulting phase (checking,
downloading, ready, up to date, or the failure's reason), and the page's changelog is the
`CHANGELOG.md` embedded at build time, parsed into versions, sections and entries. A
newer stable version for this platform's `{os}-{arch}` key, hosted under this project's
releases, must match the release workflow's tag and platform filename. `Store::fetch_large`
downloads with the same parallel segmented transfers and resumes them in `downloads/blitz/`.
The ribbon shows progress. Even for a cached download,
`blitz_fetch::release::Staged` checks the archive's size and SHA-256 against the manifest before
extracting both programs into `.blitz-update/` beside the installed ones. It records each
program's digest in memory and checks both files again before moving either installed program.

**Restart to update** saves every window's layout and swaps the programs: each installed one is
renamed to `<name>.old`, which Windows allows for a running program, and the new one takes its
place; any failure renames everything back. GPUI then restarts the new `blitz`. A release that
speaks the same protocol keeps shells running, since the old server keeps serving them and the
next server to start is the new one. A protocol change ends every window's shells first, saving
folders and output as a window close does, so the old server exits and the restarted Blitz
starts the new one. The next start removes `.old` files that are no longer in use and any
unpacked update that was never applied.

Debug builds, `target/` folders and installs that a package manager owns, recognized by their
folder (Scoop, Chocolatey, WinGet, Homebrew, Nix, Cargo, snap, Flatpak and `/usr`), never update
themselves. [ADR 0004](decisions/0004-in-place-updates.md) records the trade-offs.

### Settings and fonts

The Settings tab is a single application page. Its reserved ID is excluded from session
layouts, pane operations and history. Closing it returns to the last focused terminal.

Settings (`blitz-settings`) live in `settings.toml`. Each edit from the tab rereads the file,
validates one setting, preserves unrelated keys and comments, and replaces the file through a
temporary file in the same directory. Writes run in order off the UI thread. A broken file
must be corrected in the system editor before the form can save.
One schema validates the file, supplies the defaults and generates the commented template
written on first launch. An unusable value falls back to its default and is reported with its
line. A file that does not parse is rejected whole, and the last valid settings stay in force.
Each file that parses is copied to `settings.last-valid.toml`, so a start with a broken file
uses that copy instead of every default.
`prefs.json` holds choices made in menus and is written by Blitz through a temporary file.
A thread watches the settings file's folder, and that of its target when it is a link, with
`notify`, so editors that save by replacing the file are heard and nothing wakes to poll. It
compares the file's size and modification time, looks again every five seconds for network
drives that send no events, and polls twice a second where watching fails.

Font plugins supply a family and either bundled bytes or a download with a SHA-256 pin per
file. The frontend registers bundled and cached fonts at startup. It uses `blitz-fetch` off
the UI thread for missing families requested by settings. Range reads let the downloader
extract individual ZIP members. New fonts invalidate cached glyph coverage.

Each theme plugin contributes one complete palette. The frontend resolves `ui.theme` by
display name, ignoring ASCII case. An unknown name raises a settings warning and uses
Blitz Dark. The session server sends optional color sources alongside the existing RGB
fallbacks. Old frames without these fields still render with their original RGB values.
The frontend resolves ANSI slots 0–15 and inverse defaults at paint time, so changing themes
recolors existing frames without rewriting scrollback or restarting the PTY. Explicit RGB,
extended palette entries and program-modified palette colors retain their resolved values.

Localization plugins contribute one language tag and a TOML string table. Sections nest in
the file and flatten to dotted message keys. The frontend resolves `ui.language` ignoring
case, with English built in and `blitz.de` bundled for German. Missing keys or translations
whose `{placeholder}` set differs from the English source fall back to English, and an
unknown tag warns and uses English. Validation problems carry structured kinds so the
interface can render them in the active language. Third-party diagnostics, shell output and
terminal content keep the text their source provides.

Executable plugin tabs run on `wasmi` (`blitz-plugins::wasm`). Each tab has its own store with
32 MiB of linear memory, four tables, per-call fuel and room for 64 pending actions. Plugins never
receive native handles. Host imports expose a theme-aware character grid with style bits,
Unicode text and paste callbacks, extended keys, pointer events, clipboard copy, a native file
picker, and file storage scoped to `<data_dir>/plugin-data/<plugin-id>`. A file chosen through
the picker is handed to the plugin once. Storage paths are limited to 1024 bytes. Writes allow
up to 32 nested directories. The host checks for traversal, symlinks and Windows reparse points
before opening files. These checks are separate from the open and cannot prevent a concurrent
path replacement. Installation accepts up to 4096 archive entries and extracts at most 16 MiB
of manifest and referenced files.

Permissions remain explicit: `custom_tabs`, `keyboard_input`, `mouse_input`, `timers` and
`filesystem` are implemented today. `terminal_read`, `terminal_write` and `network` stay reserved
until scoped APIs exist. Callbacks run only from input events, timers, layout changes or file
selection, never from the paint path. Plugin tabs are saved by catalog id in `layout.json` and
restored without a terminal session; their private storage survives restarts.

## Windows experiments

Scratch experiments used Windows x64 GNU LLVM, GPUI 0.3, ghostty-vt 0.9 with libghostty-vt
1.0.1, and portable PowerShell 7.7.1. The prototypes live outside this repository.

- GPUI built and prepared 40 rows of Geist Mono in a hidden window. Visible frame pacing,
  mixed DPI, native drag handoff, and GPU throughput remain unverified.
- Two successive clients read output from one shell PID. A ConPTY cursor-position request
  stalled startup until the server forwarded Ghostty's reply.
- A 240 by 80 ASCII grid took about 255 microseconds to extract and 95 microseconds for
  synthetic loopback transfer and acknowledgment at the median. These were separate timings
  with a same-process peer, padded cells, and no real style encoding or GPU presentation.
- Four concurrent no-profile PowerShell processes reached a custom prompt in 256–267 ms.
  Each used about 30 MiB private bytes. Measure real incremental tab cost including PTY,
  scrollback, and rendering before considering dormant tab offloading at 50 MB or more.
- A minimal Wasmtime experiment interrupted an infinite loop through fuel exhaustion.
  Validate the Rust host, permissions, and realistic plugin workloads before adoption.

Measure startup, attach time, idle CPU, incremental memory, and end-to-end input latency on
each OS. Compare frame times with 6.94 ms at 144 Hz and 4.17 ms at 240 Hz. Report the workload,
hardware, and latency distribution. These budgets are targets.
