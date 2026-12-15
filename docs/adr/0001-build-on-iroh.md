# ADR-0001: Build on iroh + iroh-blobs

**Status:** accepted · 2026-12-15

## Context
Beamer needs NAT traversal without port forwarding, encryption, and verified resumable streaming of huge files. Writing hole punching, relays and a verified-streaming protocol ourselves is months of work and a security liability.

## Decision
Use `iroh` (1.x) for endpoints/connections and `iroh-blobs` for content-addressed, BLAKE3-verified transfer. Beamer competes on product: direct-only guarantee, resume, no disk doubling, speed, UI.

## Consequences
- Introduction goes through n0's public relays by default.
- We inherit iroh-blobs' store and protocol semantics; if they block a requirement (ADR-0003), we replace the store, not the transport.
- iroh-blobs is pre-1.0 (0.105); pin exact versions and upgrade deliberately.
