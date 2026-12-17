# ADR 0001 — Keep terminal sessions independent of windows

**Status** Accepted and implemented as `blitz-server` and `blitz-ipc`. See
[the architecture notes](../architecture.md#session-server).

## Context

Users need to move tabs, restart the frontend, and recover from UI crashes without losing
running commands. ConPTY can require a terminal response before the shell presents a prompt.

## Alternatives

Window-owned PTYs simplify startup but couple process lifetime to the UI. An application-wide
in-process registry supports tab movement but disappears on frontend exit. A separate local
server adds IPC and lifecycle management while allowing a fresh frontend to reconnect.

## Decision

Use a per-user session server with Tokio and Ghostty VT. Keep terminal protocol processing
in the server. Use stable IDs and versioned local IPC for a GPUI frontend. Begin with ordinary
local messages and evaluate shared memory only if realistic measurements justify it.

## Consequences

The UI can detach without terminating the shell. The server must authenticate clients,
manage orphaned sessions, isolate privileges, and support reconnect and protocol negotiation.
A server process restart still needs a separate migration or shutdown strategy.
