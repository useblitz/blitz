# ADR 0004 — Update direct installs in place from GitHub releases

**Status** Accepted and implemented in `blitz-fetch::release`, `blitz-ui/src/update.rs` and the
release workflow. See [the architecture notes](../architecture.md#updates).

## Context

The product scope asks that direct installs download updates in the background and restart on
request, that package managers keep ownership of their installs, and that sessions stay alive
across UI restarts. Blitz is two programs, the frontend and the session server, and the server
may be running shells while the frontend updates. Releases need a repeatable build that does not
depend on a maintainer's machine.

## Alternatives

- **An installer per platform** (MSI, a signed app bundle, distribution packages) with the
  platform's own update channel. Native, but three toolchains and signing identities before the
  first update ships, and no channel at all for a portable archive.
- **A separate updater process** that waits for Blitz to exit and copies files. Needed only when
  a running program cannot be replaced; every supported platform allows renaming one, so a
  second program would add a moving part without a need.
- **Signed manifests**, such as minisign or Ed25519 signatures checked against a key in the
  binary. Protects against a compromised release host, at the cost of key management in CI and a
  new dependency.
- **Release on every merge to main**, or on pushed tags.

## Decision

- A release is cut when `main` carries a workspace version without a GitHub release, after CI
  passes. Bumping the version is the only manual step; AGENTS.md says when to do it.
- Each release publishes one archive per platform and `release.json`, naming the version, the
  session protocol and each archive's URL, SHA-256 and size. Blitz reads it from the latest
  release over HTTPS with the platform's TLS stack, accepts only archives under this project's
  release URL, and verifies the archive like any pinned download before unpacking it.
- The update downloads and unpacks in the background beside the installed programs. On
  **Restart to update**, the installed programs are renamed aside and the new ones moved in,
  with a rollback, and GPUI restarts the new frontend.
- The session protocol decides what happens to shells: the same protocol keeps them running, a
  new one ends them like a window close, which keeps folders and output.
- Installs under package-manager or system folders, `target/` folders and debug builds do not
  update themselves.

## Consequences

Updating needs no extra program, installer or privilege, and works the same on Windows, macOS
and Linux for archives a user unpacked. The install folder must be writable; Blitz in
`Program Files` or another protected folder does not update itself. Trust rests on GitHub and
HTTPS: anyone able to publish a release of this repository can ship code to direct installs.
Signing the manifest is the natural next step once a key can be kept in CI. Releases cover
Windows x64, macOS on Apple silicon and Linux x64, the platforms CI verifies; other platforms
get no archive and see no update. A protocol change cannot keep shells running until the server
learns to hand sessions over.
