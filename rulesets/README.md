# Tool rulesets

A ruleset is one small declarative TOML file per command-line tool. Blitz compiles
the files in this directory in with `include_str!`, the same way it bundles plugin
manifests, and applies them to every new tab's launch environment while
`terminal.tool_rulesets` is on (the default). Because environment variables are
inert unless the tool runs, a ruleset takes effect only when its tool is in use;
there is no `PATH` lookup and nothing runs in the background.

## Format

```toml
tool = "cargo"

[[env]]
name = "CARGO_NET_RETRY"
value = "5"
docs = "https://doc.rust-lang.org/cargo/reference/config.html"
why = "Default is 3; extra attempts only follow a spurious network error."
```

- `tool` names the tool.
- `[[env]]` entries set an environment variable, but only when it is unset.
- `[[git_config]]` entries are Git-only and are passed through
  `GIT_CONFIG_COUNT` / `GIT_CONFIG_KEY_<n>` / `GIT_CONFIG_VALUE_<n>`, appended
  after any pairs the user already set. An unparsable existing count leaves
  Git untouched.
- `docs` cites the tool's current official documentation for the setting.
- `why` says why the setting cannot change the tool's results.

`docs` and `why` are required. A file that parses but is missing either, or has
an empty name or value, is rejected; a test parses every bundled file.

## Policy

Every entry must pass all of these rules. When in doubt, leave the setting out.

- Only if unset: never override a variable the user already has, whether in
  the launch environment or inherited from the process. On Windows names
  compare case-insensitively.
- Non-breaking: results and semantics must not change, only speed or
  resilience. No suppressed security output (npm audit stays on), no stale
  data (no Homebrew auto-update suppression), no CPU-saturating parallelism,
  no config-file shadowing (never `XDG_CONFIG_HOME`, `CURL_HOME` and the
  like), no daemons, no writes into user repositories.
- Verified: each value is checked against the tool's current official
  documentation before it is added, and the URL is recorded in the file.

## Bundled rulesets

| File | Setting | Value |
| --- | --- | --- |
| `git.toml` | `fetch.parallel` (Git config) | `8` |
| `npm.toml` | `npm_config_maxsockets` | `32` |
| `npm.toml` | `npm_config_update_notifier` | `false` |
| `cargo.toml` | `CARGO_NET_RETRY` | `5` |
| `pip.toml` | `PIP_DISABLE_PIP_VERSION_CHECK` | `1` |
| `uv.toml` | `UV_HTTP_RETRIES` | `5` |
| `yarn.toml` | `YARN_HTTP_RETRY` | `5` |
| `pnpm.toml` | `npm_config_fetch_retries` | `4` |

Each file records, beside the setting, its documentation URL and why it is
non-breaking.

Deliberately not included: Go, .NET/NuGet and winget have no documented
environment setting that changes only speed or resilience (Go would need
parallelism flags, and telemetry or logo switches change output, not speed).
Also excluded per the policy above: pnpm network concurrency (already scaled
automatically), uv concurrent downloads (already defaults to 50), Git
protocol and HTTP versions and filesystem-monitor settings (already optimal
defaults), and every Homebrew auto-update suppression.
