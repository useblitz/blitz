# ADR 0002 — Isolate administrator shells

**Status** Accepted and implemented as an elevated `blitz-server` on Windows and a launcher
inside the tab elsewhere. See [the architecture notes](../architecture.md#session-server).

## Context

The new-tab popover offers one administrator shell that applies only to that tab. The
session server owns every PTY and runs at the frontend's integrity level, so it cannot create
an elevated console: on Windows only an elevated process can do that, and consent for the new
process comes from the UAC prompt. Unix terminals answer the same request by running `sudo`
in the tab, which prompts inside the terminal.

## Alternatives

Windows Terminal elevates the whole window for an elevated profile. That is simple and
isolates the shell completely, but the shell lands in a second window and a second server
still has to be reached somehow. Starting `sudo.exe` (Windows 11 24H2 and later, when enabled)
inside the tab works like Unix, but it is not available on every supported Windows version.
Running a permanent elevated server would leave an elevated process behind for the whole
frontend session.

## Decision

On Windows, start a second `blitz-server` through `ShellExecuteExW` with the `runas` verb,
listening on `<endpoint>-elevated`. The offered tabs stay in the current window: the frontend
spawns their sessions on the elevated connection.

- The elevated pipe carries an explicit descriptor with a Medium mandatory label and a DACL
  for SYSTEM, Administrators and the launching user's SID, because an elevated creator would
  otherwise label it High and deny the non-elevated frontend. Its name mixes in a random
  per-process value, so another process cannot squat the pipe before consent; an elevated
  server also treats an already existing pipe as an error rather than success.
- The elevated server accepts only the frontend process that started it (`--client <pid>`,
  checked against the pipe's client process id) and leaves as soon as its last connection
  closes.
- The frontend drops the connection once no administrator tab remains, so the elevated
  process and its rights end with the last one. Administrator tabs are not saved as running
  sessions; a restart opens an ordinary shell above their restored output.
- On macOS and Linux the tab runs `sudo -- <shell>` (or `doas -- <shell>`), with none of the
  shell's plugin arguments or environment, because root would otherwise use the user's Blitz
  profile and leave root-owned files there. The row is hidden when neither launcher resolves.

## Consequences

An administrator shell is one tab among the others and needs no extra window, and no elevated
process outlives its use. While an administrator tab is open, the non-elevated frontend drives
an elevated shell; the pipe descriptor, the process check and the short lifetime bound that
channel. Administrator sessions do not survive a frontend restart, cannot be duplicated into
another elevated tab, and inherit the server's environment rather than the frontend's.
