# ADR-0005: Privacy comes from modes, not from our own crypto

**Status:** accepted · 2026-12-15

## Context
The goal is the strongest encryption and privacy we can honestly claim, while keeping the default insanely fast. Facts that shape it:
- Every byte already travels inside QUIC + TLS 1.3, authenticated by the sender's endpoint key in the ticket. Relays are blind to content but, per iroh's SECURITY.md, see both endpoint ids, both IPs and the flow between them, plus the cleartext QUIC ClientHello (ALPN, transport parameters).
- A Fast-mode ticket contains the sender's direct IP addresses: whoever sees the ticket learns them. A direct path shows each peer the other's IP.
- ~~The build uses rustls with `ring`, which has no ML-KEM, so the key exchange is classical.~~ Wrong, found in T15: iroh 1.7's default feature `tls-ring-ml-kem` puts noq's X25519MLKEM768 first in front of ring's groups.
- Tor carries only TCP streams; iroh is QUIC over UDP. n0's `iroh-tor` solves this as an iroh custom transport (id `0x544F52`) over ephemeral onion services, using a system `tor` daemon's control port. It is experimental, with no releases. (T32: we forked it onto in-process arti, so no daemon; see the T32 ticket.) Tor throughput is a few MB/s.

Speed and anonymity pull in opposite directions, so a single setting can't serve both.

## Decision
- Three modes, chosen by the sender per share: **Fast** (direct, relay fallback), **Private** (sender endpoint without IP transports, so data always goes through the relay and the ticket holds no IP), **Anonymous** (`iroh-tor`, system daemon on both computers).
- The mode is derived from the ticket's addresses. The receiver shows it and never fetches a Private or Anonymous ticket over a direct path.
- No home-made cryptography. If iroh accepts a custom rustls `CryptoProvider`, switch to `aws-lc-rs` with the hybrid X25519MLKEM768 key exchange preferred in every mode. Verify it in the handshake, not by assumption.
- A user-supplied relay URL replaces the n0 relays, so Private mode needn't trust n0 with IPs.
- A short fingerprint of the sender's endpoint id appears on both screens, for out-of-band comparison.
- Tor runs through the system daemon now. Bundling arti would mean writing our own iroh transport: later, if ever.

## Consequences
- Fast stays the default and the benchmark path; Private runs at relay speed; Anonymous is slow, and the UI says so before sharing.
- Anonymous depends on an experimental crate: pin its commit, and keep it behind a feature flag so a break can't take down the other modes.
- Private still trusts the relay operator with both IPs, unless the user runs their own relay (R18).
- If the post-quantum switch isn't clean (forked iroh, patched rustls), we stay classical and say so; we never claim it unverified.

## T15 result (2026-12-15)
- **Post-quantum already, no switch needed.** iroh 1.7 defaults: ring + X25519MLKEM768 preferred. `crates/beamer-core/tests/handshake.rs` connects to a localhost `Sender` and reads `negotiated_key_exchange_group` from the handshake: `X25519MLKEM768`. Relays and n0 DNS use the same provider.
- **aws-lc-rs: not worth it.** `iroh/tls-aws-lc-rs` also negotiates X25519MLKEM768 (same test passes). Loopback, 2 GB, 3 alternating runs each: ring 2.91–2.97 Gbit/s, aws-lc-rs 2.89–2.91 Gbit/s; disk-bound, no difference. aws-lc-rs adds a cmake/C build on Windows CI, so we stay on the default.
- The hybrid group only protects against a future quantum attacker recording traffic now; endpoint authentication stays Ed25519 (classical), which is fine: it can't be broken retroactively.
- Competitors (from their protocol docs, not re-measured): croc uses a PAKE over an elliptic curve (default `siec`) then AES-256-GCM; magic-wormhole uses SPAKE2 over Ed25519 then NaCl secretbox. Both classical.

## T19 result (2026-12-15)
- `iroh-tor-transport` pinned to rev `55b19c5`, feature `tor` (on by default in the CLI and desktop; `--no-default-features` drops it). It finds the peer from the endpoint id alone, so an Anonymous ticket has no addresses at all; that is how the receiver reads the mode.
- Localhost, both onion services on one machine: offer in 12.7 s, 0.95 MB/s.
- **`cargo audit` fails with the feature on**: RUSTSEC-2022-0093 (ed25519-dalek 1.0.1), RUSTSEC-2024-0344 and RUSTSEC-2026-0620 (curve25519-dalek 3.2.0), all via `torut` 0.2.1 inside iroh-tor-transport, used for the onion service key. The iroh connection itself (TLS, endpoint key) doesn't use them. Not ignored: they stay visible until upstream moves to dalek 2/4. If that doesn't happen, make `tor` opt-in. **T32 update:** torut is gone with the move to arti, and those three with it. arti 0.49 brings two others: RUSTSEC-2023-0071 (`rsa` 0.9, Marvin timing attack on RSA decryption; a Tor client only verifies relay RSA signatures, never decrypts with an RSA private key) and RUSTSEC-2026-0387 (`crypto-bigint` 0.5 via `elliptic-curve`, from arti's key crates; our keys are ed25519). No patched version within arti 0.49. Not ignored, same reason as before.
