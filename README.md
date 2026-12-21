# ⚡ Blitz

[![CI](https://github.com/useblitz/blitz/actions/workflows/ci.yml/badge.svg)](https://github.com/useblitz/blitz/actions/workflows/ci.yml)

Blitz is a native terminal emulator for Windows, macOS, and Linux, written in Rust with
GPUI and Ghostty’s terminal engine. Arrange tabs into split panes, search your scrollback,
and restart the app while your shells keep running.

**Development status** — Blitz is pre-release. Build it from source to try it today, or
unpack a [release archive](https://github.com/useblitz/blitz/releases) for Windows x64,
macOS on Apple silicon or Linux x64 into a folder of your own, where it
[updates itself](docs/guide.md#updates).
Development has been verified on Windows. Feedback from macOS and Linux users is welcome.

[Build from source](#build-from-source) · [User guide](docs/guide.md) ·
[Contributing](CONTRIBUTING.md) · [Changelog](CHANGELOG.md)

## What you can do

- **Turn tabs into panes.** Drag a tab onto a terminal to split it. Drag it back to the
  tab strip to undo the split. Switch between horizontal and vertical tabs.
- **Keep a job running.** Choose **Quit and keep shells running** and reopen Blitz to
  reconnect. A separate session server also keeps ordinary shells alive if the UI crashes.
- **Find a command or its output.** Search shell history in the Command Bar, filter tabs
  by title, or search scrollback with plain text or regular expressions.
- **Choose your shell.** Use a local shell or let Blitz download and verify a private copy
  of PowerShell, Nushell or Xonsh on first use, plus opt-in tools such as hyperfine.
- **Make it your own.** Change themes, fonts, and layout without restarting. Enable
  optional WebAssembly plugins such as SQLite Browser under **Settings → Plugins**.

## Build from source

Install [Git](https://git-scm.com/), [stable Rust](https://rustup.rs/), and
[just](https://just.systems/). If you already have Rust, you can install just with
`cargo install --locked just`.

<details>
<summary>Linux build dependencies (Ubuntu)</summary>

Blitz supports Wayland and X11. Install the development packages used by
[CI](.github/workflows/ci.yml) before building.

```sh
sudo apt-get update
sudo apt-get install -y build-essential pkg-config libasound2-dev libxkbcommon-x11-dev \
  libwayland-dev libfontconfig1-dev libxcb1-dev libxcb-xkb-dev libx11-xcb-dev libvulkan-dev
```

</details>

```sh
git clone https://github.com/useblitz/blitz.git
cd blitz
just run
```

`just run` builds the session server and opens Blitz. For an optimized build, run
`just release`. Keep `blitz` and `blitz-server`, and on Windows `conpty.dll` and `OpenConsole.exe`, together in
`target/release/` or copy them all to the same directory. Builds in `target/` do not update themselves.

## First session

| Action | Windows and Linux | macOS |
| --- | --- | --- |
| Open a tab | Ctrl+Shift+T | Cmd+T |
| Split right | Alt+Shift+R | Cmd+D |
| Split down | Alt+Shift+B | Cmd+Shift+D |
| Search output | Ctrl+F | Cmd+F |
| Open the Command Bar | Ctrl+Shift+K | Cmd+K |
| Open Settings | Ctrl+, | Cmd+, |

**Closing a tab or window ends its shells.** To leave a job running, use **Quit and keep
shells running** instead. Elevated shells end when the app quits, and live sessions do
not survive a reboot.

Blitz can also restore a layout with fresh shells and encrypted scrollback. To restore
only the layout, set `restore_history = false` under `[terminal]` in `settings.toml`.

See the [user guide](docs/guide.md) for [keyboard shortcuts](docs/guide.md#keyboard-shortcuts),
[shell profiles](docs/guide.md#shells-and-profiles), [settings](docs/guide.md#settings),
and [plugin permissions](docs/guide.md#webassembly-plugins).

## Help and contributions

[Open an issue](https://github.com/useblitz/blitz/issues) with your OS, shell, steps to
reproduce, and what you expected to happen. For a stalled session, start with the
[troubleshooting guide](docs/guide.md#troubleshooting-a-stalled-session).
Report vulnerabilities privately using the [security policy](SECURITY.md).

Code, documentation, and bug reports are welcome. Read the
[contributing guide](CONTRIBUTING.md) for the development workflow and checks.
The [roadmap](docs/product.md), [architecture](docs/architecture.md), and
[design system](docs/design-system.md) explain the project’s direction.

## License

Blitz is available under the [MIT License](LICENSE-MIT) or
[Apache License 2.0](LICENSE-APACHE), at your option. Third-party assets retain their own licenses.
