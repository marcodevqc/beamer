# Beamer v1 — Spec

Send files of any size (500 GB+) between two computers on different networks. Encrypted end to end, no port forwarding, resumable, as fast as the link allows. Desktop app + CLI over one Rust core.

## Users and the core loop

1. **Sender** picks files or a folder. Beamer shows a **ticket** (QR code, copy button, `beam://` link) and stays open while sharing.
2. **Receiver** pastes or scans the ticket. Beamer shows the **offer**: file list, total size, sender id. Receiver picks a destination; Accept is enabled only if the destination has enough free space.
3. Data streams directly peer to peer. Both sides show live throughput, ETA, per-file progress and the **path badge** (direct / relay, IPv4/IPv6, RTT).
4. If the transfer is interrupted (network drop, app closed, reboot), re-opening the same ticket resumes from the last verified chunk.
5. On completion the files sit in the destination with their original folder structure. The ticket stops working (one-time by default).

## Requirements

### Transfer
- R1 Transport is iroh (QUIC, hole punching, relay). Data integrity via iroh-blobs BLAKE3 verified streaming; every received chunk is verified before it is written as complete.
- R2 Resume across process restarts: receiver partial state is persisted on disk; re-using the ticket continues, never re-downloads verified data.
- R3 **No doubled disk usage.** Sender imports files by reference (`ImportMode::TryReference`), never copies them into a store. Receiver's store lives inside the destination's filesystem (`<dest>/.beamer-partial/`) and export uses `ExportMode::TryReference` so finishing is a move, not a copy. If the store ignores reference mode, a spike must prove an alternative before v1 ships (see ADR-0003).
- R4 Throughput target: saturate a 1 Gbps link on a direct path. Measured by `scripts/bench` against croc, magic-wormhole and sendme with a 10 GB file, LAN and cross-network.

### Network policy
- R5 Default: direct preferred, relay fallback. Public n0 relays.
- R6 **Direct-only mode** (setting + `--direct-only`): no blob request is issued until the connection's selected path is a direct IP path; if the selected path switches to relay mid-transfer, the transfer pauses and reports it. Relay is still used for the introduction (see ADR-0002).
- R7 Path badge driven by `Connection::path_events()`.

### Tickets
- R8 Ticket = iroh `BlobTicket` (long base32), rendered as QR + copy + `beam://<ticket>` link.
- R9 One-time by default: sender stops serving after the first receiver completes. "Keep sharing" toggle serves until closed.

### Receiving safely
- R10 Receiver sees the offer and must Accept before any file data is fetched.
- R11 Free-space preflight on the destination; Accept disabled with a clear message if it won't fit.
- R12 **All sender-provided names are untrusted.** Reject absolute paths, `..`, empty/`.` segments, Windows reserved names (`CON`, `PRN`, `AUX`, `NUL`, `COM1-9`, `LPT1-9`, with any extension), characters illegal on Windows (`<>:"\|?*` and control chars), trailing dot/space. Resolved target must stay inside the destination. Covered by tests.

### Folders
- R13 Folder structure and empty directories preserved. Symlinks skipped with a warning listed in the offer. No permissions/ownership transferred.

### Privacy
- R14 No telemetry, analytics or crash reporting.
- R15 **Three modes, picked by the sender per share** (default from Settings, `--mode fast|private|anonymous` on the CLI). See ADR-0005.
  - **Fast** (default): today's behaviour, R5/R6. Both peers see each other's IP; the relay sees both IPs and that they talk.
  - **Private**: the sender's endpoint has no IP transports (`clear_ip_transports`), so the ticket carries only the relay URL + endpoint id and file data always crosses the relay. The receiver never learns the sender's IP. Speed is whatever the relay carries.
  - **Anonymous**: Tor via our fork of `iroh-tor` on in-process arti (no daemon to install, T32). Neither the other peer nor any relay learns either IP. Slow: 0.27 MB/s measured across the real Tor network (T32). Tor failing to start or connect → clear message, never a silent fallback to another mode. The receiver shows its half of the circuit (guard, middle, rendezvous relays).
  - The receiver reads the mode from the ticket's addresses and shows it in the offer; it never downgrades it (a Private or Anonymous ticket is never fetched over a direct path).
- R16 **No encryption of our own.** All confidentiality and authentication come from iroh's QUIC/TLS 1.3 and endpoint keys. Every connection uses the post-quantum hybrid key exchange X25519MLKEM768 (iroh 1.7 default, ring + ML-KEM; verified by `tests/handshake.rs`, T15). Endpoint authentication is Ed25519.
- R17 **Fingerprint:** sender and receiver screens show the same short code derived from the sender's endpoint id, to compare out of band. Shown, not required.
- R18 **Own relay:** a Settings field (and `--relay <url>`) replaces the n0 relays with the user's own; used by every mode that needs a relay.
- R19 A fresh endpoint key per app run (already true): two shares from different runs can't be linked by key.
- R20 Claims: README and UI state only what is verifiable (protocol names, measured numbers). Never "unmatched", "military-grade" or similar.

## Bar vs the competition

"Better" means measured, not claimed. Each row is a check a ticket must pass; README claims only what T09 measured. Competitor behaviour below is to be confirmed in T09, not assumed.

| Beamer must | Compared with | Proved by |
|---|---|---|
| Beat or match throughput on the same link (10 GB, LAN + cross-network) | croc, magic-wormhole, sendme (same iroh stack: our floor) | T09: loopback ✓ (2.30, matching sendme 2.30; wormhole 1.90, croc 1.11 Gbit/s), LAN + cross-network pending |
| Show what the data path is, live, and refuse relay when asked | croc / wormhole route via relays when direct fails, without a guarantee switch | T07 ✓ (R6, R7) |
| Resume after a crash without re-sending verified bytes (loses ≤ 0.5 s) | wormhole has no resume | T05 ✓ |
| Peak disk = file size + ~0.5%, no copy on either side | anything that stages into a cache | T02 ✓ (ADR-0003) |
| Show the offer (names, verified sizes) and wait for Accept before any data | — | T03 ✓ (R10) |
| Reject hostile names before writing anything | — | T01 ✓, T03 ✓ |
| A desktop app as fast as the CLI, on Linux and Windows | sendme / croc are CLI only; LocalSend is LAN only | T11–T14 |
| Zero telemetry, no account | cloud senders | R14 |
| Hide your IP from the receiver (Private) or from everyone (Anonymous, Tor), chosen per share | wormhole has `--tor`; croc can reach its relay through `--socks5`; sendme has neither | T16 ✓, T19 ✓ |
| Post-quantum key exchange on every transfer | croc (PAKE + AES), wormhole (SPAKE2 + NaCl): classical | T15 ✓ |
| Send a text message, read with the offer, never written to disk (CLI stdin/stdout too) | croc / wormhole `--text`, LocalSend messages | T20 ✓ |
| Leave out files by name (`--exclude .git,'*.tmp'`) | croc `--exclude` | T20 ✓ |
| Terminal QR (`--qr`) and shell completions | croc `--qr`; wormhole completions | T20 ✓ |
| Existing files: asked before any data moves; replace only after the new file is verified, or keep both | croc `--overwrite` | T22 ✓ |

## Surfaces

- **beamer-core** (Rust lib): everything above, no UI. Async API; progress arrives through a callback the CLI turns into a progress bar and the desktop forwards over a Tauri channel.
- **beamer-cli**: `beamer send <paths…> [--keep-sharing] [--exclude <names>] [--qr]`, `beamer send --text <text|->`, `beamer completions <shell>`, `beamer receive <ticket> [--to <dir>] [--yes] [--direct-only] [--overwrite | --keep-both]`. Plain progress bar.
- **desktop** (Tauri v2 + React/TS + Tailwind v4 + shadcn/ui + Motion + Lucide): dark "instrument" aesthetic — live throughput graph, monospace numerics, one accent, path badge front and centre. Screens: Home (Send / Receive), Sharing (ticket + QR + live peers), Offer (accept/reject), Transfer (live), Done, Settings (direct-only, keep-sharing default).

## Platforms and release

Linux + Windows. GitHub Actions on tag: Linux AppImage + .deb + CLI binary, Windows MSI/NSIS + CLI exe, unsigned (README notes SmartScreen). Public at github.com/marcodevqc/beamer; prebuilt releases wait for T14.

## Out of scope (v1)

Paired devices, short word codes, folder delta-sync, tray/background service, TUI, Android, bundled Tor (arti), 10 Gbps tuning, LAN mDNS discovery (`iroh-mdns-address-lookup`), macOS testing.

## Done means

- Core integration tests: send → receive, interrupt → resume, hashes match, hostile-name corpus rejected, direct-only gate.
- CLI transfers a real 10 GB file between two networks; benchmark numbers in README.
- Desktop app passes a visual pass (chrome-devtools screenshots, a11y) and the full loop works end to end.
