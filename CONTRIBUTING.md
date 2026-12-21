# Contributing to Blitz

## Development loop

Use stable Rust, edition 2024. Keep your native host toolchain. Install rustfmt, Clippy,
`just`, and `cargo-deny` as shown below. Check in Cargo.lock.

After [setting up Blitz](README.md#build-from-source), install the development checks.

```sh
rustup component add rustfmt clippy
cargo install --locked cargo-deny
just check
```

For a quick test with Rust alone, run `cargo test --locked --workspace`. `just run` builds
`blitz-server` before starting Blitz, which looks for it beside its own executable. A running
server locks that file, so close every Blitz window before rebuilding the server. Set
`BLITZ_SERVER_DIR` to a folder of your own to run a separate server, for example while testing.

| Command | Purpose |
| --- | --- |
| `just` | List recipes |
| `just run` | Build the session server and launch Blitz |
| `just conpty` | On Windows, fetch the pinned OpenConsole into `target/debug/`; `run`, `fresh`, `release` and `dist` do this themselves |
| `just release` | Build optimized Blitz and session server binaries in `target/release/` |
| `just dist` | Build maximum-optimization release binaries in `target/dist/` |
| `just fresh` | Launch Blitz temporarily like a fresh install with isolated `BLITZ_CONFIG_DIR`, `BLITZ_DATA_DIR` and `BLITZ_SERVER_DIR` under the system temp folder, removed after exit. Leaves existing user config and data untouched |
| `just fmt` | Apply rustfmt |
| `just test` | Run workspace tests and doctests with Cargo |
| `just nextest` | Run cargo-nextest and doctests, as in CI |
| `just lint` | Check all targets and features with Clippy |
| `just docs` | Build Rustdoc with warnings denied |
| `just deps` | Check advisories, licenses, bans, and dependency sources |
| `just check` | Run formatting checks, lint, Cargo tests, docs, and dependency checks |

Install the optional runner with `cargo install --locked cargo-nextest`. CI checks Windows,
macOS, and Linux. Linux also formats, lints and rebuilds the standalone WebAssembly plugins
before testing. Windows and macOS test the checked-in modules. When changing a plugin, install
`wasm32-unknown-unknown` with rustup and follow the [CI build steps](.github/workflows/ci.yml)
to update its bundled module.

Keep builds warning-free. Fix causes before adding narrow, explained exceptions.
Use cargo-audit and cargo-machete for focused vulnerability and unused dependency reviews.

## Names and formatting

Use American English, UTF-8, LF, and a 100-character line width. Keep unbreakable identifiers
and URLs intact. Indent Rust with four spaces and JSON and YAML with two. Use rustfmt and
the [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/). Keep documentation
free of decorative symbols and emoji.

| Scope | Form | Example |
| --- | --- | --- |
| Product, frontend, session server | Exact names | Blitz, `blitz`, `blitz-server` |
| Cargo package, crate import | kebab-case, snake_case | `blitz-core`, `blitz_core` |
| Modules, functions, variables, TOML keys | snake_case | `tab_bar`, `font_size` |
| Types and traits | PascalCase | `TerminalSession` |
| Constants and environment | SCREAMING_SNAKE_CASE | `MAX_SCROLLBACK`, `BLITZ_CONFIG_DIR` |
| Plugins | Namespaced kebab-case | `blitz.geist-mono` |
| Application commands | Dotted snake_case | `tabs.close_others` |

## Engineering principles

- **KISS and YAGNI.** Prefer a small concrete implementation. Introduce extension points when
  real callers need them. Prefer established crates and justify new dependencies.
- **DRY and the Rule of Three.** Give shared behavior one owner. A third similar use is a
  good time to consider extraction. Name modules for the responsibility they own.
- **SOLID and separation of concerns.** Favor composition, single responsibility, and dependency
  inversion. Use narrow interfaces where the domain meets the OS, terminal engine, or UI.
- **Make invalid states unrepresentable.** Use typed IDs, enums, exhaustive matches, and
  explicit boundary types. Prefer borrowing, immutability, early returns, and explicit imports.
- **Least astonishment and progressive disclosure.** Preserve familiar desktop and terminal
  behavior. Expose advanced controls when useful.
- **Least privilege and graceful degradation.** Keep plugin permissions explicit and optional
  feature failures isolated. Fail fast on broken internal invariants.

## Architecture and terminology

Apply hexagonal architecture at external boundaries, domain-driven naming, and unidirectional
data flow. See [architecture](docs/architecture.md). A command names a user operation.
An action requests a change. An event records what happened. Keep resources under explicit
ownership and avoid global mutable state.

A native **window** contains a **ribbon** and **tabs**. A tab is a **pane** or an application
page. Tabs shown together form a **split**, a tree of panes. A pane views a persistent
**session** containing terminal state and a PTY.
A **shell** is the interpreter. A **profile** describes a launch. A **workspace** is a saved
layout and launch configuration. A **plugin** is an installable package. A **theme** is a
declarative plugin.

Use Tokio in the session server and GPUI's executor in the frontend. Keep GPUI out of terminal
and domain code. Isolate OS-specific work and vendor types at adapters. Keep persistent settings
separate from runtime state. Version IPC and the plugin API independently.

### Adding a shell

Use managed packages for new shells. Follow the [Nushell manifest](plugins/blitz.nushell/plugin.toml)
and the [installation model](docs/architecture.md#managed-shells). Supply a pinned release per
supported OS and architecture, an isolated profile, the official logo and its license. Keep
shell-specific arguments in the manifest. Use an installed program only for an explicit system
integration, such as Command Prompt. Never fall back from a managed package to a PATH lookup.
A shell that runs on an interpreter, like the [Xonsh manifest](plugins/blitz.xonsh/plugin.toml),
pins the interpreter as a portable runtime, adds its packages as layers and names an entry.

Test a fresh install without the shell on PATH, offline reuse, checksum failure, and launch
through the session server. Keep downloads and verification off the UI thread.

## Reliability and performance

- Prefer thiserror for library errors, anyhow for app context, and tracing for diagnostics.
  Propagate errors or explain recovery. Give users a corrective action. Explain any unavoidable
  production `expect` or `unwrap`. Never log sensitive input, credentials, or terminal output
  by default. The one approved exception stores terminal output: history restore keeps it
  encrypted under a key in the OS credential store, deletes it once read, and is turned off
  by `terminal.restore_history`. Never add another plaintext copy.
- Inherit workspace lints in every crate. Unsafe code is denied by default. Scope necessary
  exceptions to reviewed adapters, expose safe APIs, and document each invariant with `SAFETY:`.
- Keep blocking work off the UI thread. Bound queues and caches, batch work, avoid repeated
  grid copies, virtualize large lists, and load optional features lazily. Skip hidden surfaces
  and idle redraws.
- Measure release builds. For performance claims, include reproducible workloads, hardware,
  before and after results, and p50, p95, and p99 latency where meaningful. Use Criterion
  for repeatable microbenchmarks.

## UI contributions

**Check Element, then [Affect UI](https://www.affectui.com/components), before creating any
component.** Blitz follows Element's design language almost one to one and folds in Affect UI
where it handles a state better. Study the closest live example in each, including motion,
focus, shortcuts, and reduced motion. Include the references and what changed in the PR. If
no equivalent exists, name the closest pattern. Implement the behavior independently in GPUI.
Preserve notices for reused open-source assets. Use [Radix Icons](https://www.radix-ui.com/icons)
at their 15 px grid. When Radix has no suitable icon, draw one in its style: a 15 px viewBox,
one filled `currentColor` path, and 1 px strokes with round ends.

Follow the [design system](docs/design-system.md). Use design tokens, Atomic Design,
direct manipulation, spatial continuity, keyboard parity, and progressive disclosure.
Apply Fitts's law to hit targets and Hick's law to choice density. Aim for WCAG 2.2 AA where
applicable to native controls.

## Tests and documentation

Use descriptive behavior names and Arrange–Act–Assert. Add regression tests for reproducible
bugs where practical. Cover domain logic with unit tests and boundaries with integration tests.
Use end-to-end workflows for user interactions, golden output for VT behavior, snapshots for
stable UI states, property tests for invariants, and fuzzing for parsers and IPC.

Use Rustdoc for public APIs. Explain intent and constraints in comments. Use Markdown and
Mermaid for project docs. Record consequential decisions in numbered ADRs under
`docs/decisions/` with status, context, alternatives, decision, and consequences. Organize
user guides using Diátaxis (tutorials, how-to guides, reference, and explanation).

## Changes and releases

Use trunk-based development on `main` with short-lived branches such as `feat/vertical-tabs`.
Keep commits atomic and separate unrelated formatting. Follow Conventional Commits 1.0.0.
Write an imperative, lowercase subject without a trailing period, e.g.
`feat(tabs): support vertical layouts`. Types include `feat`, `fix`, `perf`, `refactor`,
`style`, `test`, `docs`, `build`, `ci`, `chore`, and `revert`.

Explain behavior, validation, and platform coverage in pull requests. Document configuration
migrations and user-visible changes. Follow Semantic Versioning 2.0.0 from 0.1.0 and Keep a
Changelog. Keep nightly and stable distribution channels distinct.

Releases are cut by bumping the workspace version on `main`: once CI passes, the
[release workflow](.github/workflows/release.yml) builds `just dist` binaries per platform and
publishes them with a `release.json` manifest, which installed copies use to
[update themselves](docs/architecture.md#updates). [AGENTS.md](AGENTS.md#versions-and-releases)
says when and how to bump.

Contributions are dual-licensed under MIT OR Apache-2.0 unless explicitly agreed otherwise.
Review dependency and asset licenses, record required attribution, and update deny.toml when
adding a newly reviewed license.
