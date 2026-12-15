# ADR-0002: Direct-only mode gates data on the selected path

**Status:** accepted · 2026-12-15

## Context
Two machines behind NAT need a third party to exchange addresses before hole punching. iroh's relay does both introduction and data fallback, and has no built-in "introduce only" switch. Disabling the relay (`RelayMode::Disabled`) also kills introduction across networks.

## Decision
Keep the relay enabled. In direct-only mode the receiver opens the connection, watches `Connection::path_events()` / `paths()`, and issues no blob request until the selected path `is_ip()`. Timeout (default 30 s) → fail with "no direct path possible". If the selected path becomes relay mid-transfer, cancel the request and surface it; resume continues when a direct path returns.

## Consequences
- File bytes never cross a relay in direct-only mode; QUIC handshake/control frames may (end-to-end encrypted).
- Some networks (symmetric NAT/CGNAT both sides) will never get a direct path; the UI must explain that and offer default mode.
