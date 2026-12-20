<h1 align="center">Beamer</h1>

<p align="center">
  <b>Send files of any size straight to another computer.</b><br>
  End-to-end encrypted, peer to peer, resumable. No account, no upload, no port forwarding.
</p>

<p align="center">
  <a href="https://github.com/marcodevqc/beamer/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/marcodevqc/beamer/actions/workflows/ci.yml/badge.svg"></a>
  <img alt="License: MIT or Apache-2.0" src="https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-blue">
  <img alt="Status: pre-release" src="https://img.shields.io/badge/status-pre--release-orange">
</p>

<p align="center">
  <img src="docs/images/offer.png" alt="Beamer's offer screen: 5 files, 11.6 GB, Private mode, fingerprint, the file list, free space, and a Keep both / Replace choice for files already in the folder" width="900">
</p>

Pick a folder, send the ticket, and the other side downloads it directly from your disk: a 500 GB folder works the same as a photo. If the connection drops, or either computer reboots, running the same ticket again picks up from the last verified chunk.

Beamer is a Rust core with three front ends: a **CLI**, a **desktop app** (Tauri) and an **Android app** (the same Tauri app). It is built on [iroh](https://github.com/n0-computer/iroh) for QUIC connections, hole punching and relays, and [iroh-blobs](https://github.com/n0-computer/iroh-blobs) for BLAKE3-verified streaming.

## Why Beamer

- **Fast.** QUIC windows sized for long links and BBRv3 congestion control: at 100 ms round trip it moved data at 705 Mbit/s where iroh's defaults (which sendme uses) manage 92, and with 1% packet loss at 50 ms it kept 369 Mbit/s where they fell to 3. In memory it transfers 35% faster than sendme, and it hashes a folder on every core ([benchmark](#benchmark)).
- **Nothing is copied.** The sender reads files where they are. The receiver downloads into the destination's own disk and finishes with a move, so peak disk use is the file size plus about 1%.
- **You see it before you take it.** The receiver gets the offer first: names, verified sizes, what was left out, and whether it fits. Nothing downloads until you accept.
- **Hostile names are refused.** `../`, absolute paths, Windows device names (`CON`, `NUL`…), illegal characters and names that would collide on a case-insensitive disk are all rejected before anything touches the disk. Links in the destination can't lead files outside it.
- **Resumes.** Interrupted transfers continue from what's already verified on disk, even across restarts.
- **Shows the real path.** A live badge says whether data is going direct or through a relay, over IPv4 or IPv6, and the round-trip time. `--direct-only` refuses relayed data outright.
- **Existing files are your call.** Stop, replace (only after the new file is verified), or keep both as `name (1).ext`. Identical files are left alone.

## Privacy modes

Chosen by the sender for each share. The receiver reads the mode from the ticket and can't downgrade it.

| Mode | Who sees your IP | Speed |
|---|---|---|
| **Fast** (default) | The receiver, the relay if one is needed, and the local network (Beamer announces itself by mDNS so two computers on the same network find each other without a relay) | Direct when possible |
| **Private** | The relay only. The ticket carries no IP addresses, and data always goes through the relay. | Whatever the relay carries |
| **Anonymous** | Nobody: both sides go through Tor, built into Beamer | Slow (0.27 MB/s measured across the Tor network) |

- Every connection uses QUIC with TLS 1.3 and the **post-quantum hybrid key exchange X25519MLKEM768**. Endpoints are authenticated with Ed25519. Beamer adds no cryptography of its own.
- Both screens show a short **fingerprint** of the sender's key (`6IZQ-IB23-F65C-UWTP`). Compare it by voice or chat to be sure the ticket is theirs.
- **Your own relay** can replace the public n0 relays (`--relay https://…`, or in Settings).
- **Photo metadata** can be removed before sending (Settings, or `--strip-metadata`): EXIF, XMP, IPTC and comments go, the image data stays byte for byte, and the rotation is kept.
- A new key every run, and no telemetry, analytics or crash reporting.

### Run your own relay

On a server with a public IP and a DNS name pointing at it (TCP ports 80 and 443 open), write `/etc/iroh-relay/config.toml`:

```toml
[tls]
hostname = "relay.example.org"
cert_mode = "LetsEncrypt"
cert_dir = "/var/lib/iroh-relay/certs"
contact = "you@example.org"
```

Then start it, with the certificate fetched automatically:

```sh
docker run -d --restart unless-stopped --name iroh-relay -p 80:80 -p 443:443 \
  -v /etc/iroh-relay:/etc/iroh-relay:ro -v iroh-relay-certs:/var/lib/iroh-relay/certs \
  n0computer/iroh-relay:v1.7.0 -c /etc/iroh-relay/config.toml
```

`curl https://relay.example.org/healthz` should answer. Then send with `beamer send --mode private --relay https://relay.example.org …` (or set it in Settings). The receiver doesn't need the flag: the ticket names the relay. Use the same iroh version as Beamer (1.7). The relay only ever sees encrypted traffic.

<p align="center">
  <img src="docs/images/sharing.png" alt="The sharing screen: mode, fingerprint, the ticket with copy buttons and a QR code of the beam:// link" width="900">
</p>
<p align="center"><sub>Screenshots from the browser preview of the desktop app, with sample network values.</sub></p>

## CLI

```console
$ beamer send holiday --exclude '*.tmp'
Fast: direct when possible, relay fallback. Anyone with the ticket sees the sender's IP; the two computers see each other's.
Preparing 1 item(s)… (hashing; large files take a while)

On the other computer:
  beamer receive blobaasy3i34ghzqjavidwdwzh4dqasfeb5hpqvlzr53qx3ahfrhjmuo4aataafnkwibr2…

Fingerprint: ONG2-JB74-646Z-27M5  (the receiver sees the same code)
One-time ticket: stops after the first receiver finishes. Ctrl-C to cancel.
```

```console
$ beamer receive blobaasy3i34ghzqjavidwdwzh4dqasfeb5hpqvlzr53qx3ahfrhjmuo4aataafnkwibr2… --to ~/Downloads
Connecting…
Offer: 2 file(s), 32.00 MB
Fingerprint: ONG2-JB74-646Z-27M5  (compare with the sender's)
    30.00 MB  holiday/day-1.mkv
     2.00 MB  holiday/photos/IMG_0412.heic

Save to /home/you/Downloads? [y/N] y
[####################] 100.0%  32.00 MB / 32.00 MB  76.76 MB/s  0 s left  direct IPv4 0 ms
Done: 32.00 MB in 0.4 s (76.76 MB/s)
```

The ticket is shortened above. `send` prints only the ticket on stdout and everything else on stderr, so `beamer send … | wl-copy` works.

| Command | |
|---|---|
| `beamer send <paths…>` | Share files and folders. One-time by default; `--keep-sharing` serves until you stop it; `--expire 2h` lets nobody new in after two hours. |
| `beamer send --text "hi"` / `--text -` | Send a message (up to 1 MB). The receiver reads it with the offer and nothing is written to disk. |
| `--mode fast\|private\|anonymous` | Pick the privacy mode. |
| `--exclude .git,node_modules,'*.tmp'` | Leave out names (case-insensitive; `*.x` matches by ending). |
| `--qr` | Also print the `beam://` link as a QR code. |
| `--strip-metadata` | Send JPEG, PNG and WebP photos without location, camera, dates and comments. The image data is unchanged, and so is your file. |
| `beamer receive <ticket\|beam://…>` | Read the offer, then accept. Run it again to resume. |
| `--to <dir>` `--yes` `--direct-only` | Choose the destination, skip the prompt, refuse relays. |
| `--overwrite` / `--keep-both` | What to do with files already in the destination. |
| `beamer completions <shell>` | Shell completions (bash, zsh, fish, …). |

## Install

Download the CLI or the desktop app for Linux (`.deb`, `.rpm`, or `.AppImage` for glibc 2.39+ such as Ubuntu 24.04 and Arch), Windows (`.msi`, setup `.exe`) or macOS (universal `.dmg` for Apple Silicon and Intel) from [Releases](https://github.com/marcodevqc/beamer/releases), and check it against `SHA256SUMS`. The installers add Beamer to "Open with" on Linux and macOS, and a right-click "Send with Beamer" on Windows (setup `.exe` only); the files open on the Send panel of the running app. From v0.1.4 on, the desktop app asks GitHub for a newer release at start (Settings can turn this off) and offers it; it installs only on your click and only if it carries Beamer's update signature.

Android (from v0.1.5): `beamer-…-android-arm64.apk` on the same Releases page; allow "Install unknown apps" for your browser or file manager once. It sends and receives like the desktop app, Anonymous mode included, with two differences: picked files are copied into the app's cache before sending (Android only hands out file streams), and received files go to `Download/Beamer`. Updates come as a new APK; the app doesn't check for them.

The builds aren't signed with a developer certificate yet:
- **Windows:** SmartScreen warns before the first run.
- **macOS:** the app is blocked the first time. Open it once, then allow it under System Settings → Privacy & Security → Open Anyway. For the CLI, run `xattr -d com.apple.quarantine beamer` after unpacking.

Or build from source with Rust 1.91 or newer:

```sh
# CLI
cargo install --locked --path crates/beamer-cli
# without Anonymous mode (drops the built-in Tor transport and 19 MB):
cargo install --locked --path crates/beamer-cli --no-default-features
```

The desktop app needs Node.js, pnpm and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS:

```sh
cd apps/desktop
pnpm install
pnpm tauri dev      # or: pnpm tauri build
```

Anonymous mode needs nothing installed: Tor ([arti](https://gitlab.torproject.org/tpo/core/arti)) runs inside Beamer. The first Anonymous share after starting the app waits for Tor to connect; Tor's directory cache is kept between runs, onion keys are not written to disk. Each side sees its own three relays (guard, middle, rendezvous) with their country and flag, looked up offline in arti's built-in geoip database (it adds 8 MB to the binary); the other side's half stays hidden, by design. Tested over the real Tor network on Linux, Android (emulator, both directions) and the Windows CLI under Wine; macOS is covered by CI builds only.

## Benchmark

<p align="center">
  <img src="docs/images/benchmark.gif" alt="Animated race of a 10 GB transfer: beamer and sendme finish in about 35 s at 2.30 Gbit/s, magic-wormhole in 42.1 s, croc in 71.8 s" width="900">
</p>

One machine (loopback), a 10 GB random file, SATA SSD (btrfs). `scripts/bench` reproduces it, and `scripts/bench-gif.py` draws the animation from its output ([raw output](docs/images/benchmark.txt)).

| Tool | Transfer | Gbit/s | Peak disk vs file |
|---|---|---|---|
| **beamer** | 34.9 s | **2.30** | +1.3% |
| sendme 0.37.3 | 34.8 s | 2.30 | +2.0% |
| magic-wormhole 0.25.0 | 42.1 s | 1.90 | +1.2% |
| croc 10.7.0 | 71.8 s | 1.11 | +1.2% |

Beamer and sendme tie here because the SSD is the limit for both (it was 78–86% busy). The differences show once the disk or the distance changes:

**Far links.** iroh's default QUIC windows hold 1.25 MB per stream, sized for 100 Mbit/s at 100 ms, and a file goes over one stream, so throughput falls as the round trip grows. Beamer sizes them for 1 Gbit/s at up to ~500 ms. Measured with `crates/beamer-core/examples/rtt_bench.rs`: a 2 GB file through a local UDP proxy that delays every packet ([raw output](docs/images/rtt-bench.txt)).

| Round trip | iroh defaults (as in sendme) | Beamer |
|---|---|---|
| 20 ms | 360 Mbit/s | **1173 Mbit/s** |
| 50 ms | 173 Mbit/s | **778 Mbit/s** |
| 100 ms | 92 Mbit/s | **705 Mbit/s** |
| 200 ms | 47 Mbit/s | **433–479 Mbit/s** |

**Lossy links.** QUIC's default congestion control (Cubic) reads every lost packet as congestion and halves its speed, so a little random loss, as on Wi-Fi or a long path, stalls it. Beamer uses BBRv3, which paces by measured bandwidth instead. Same harness, 50 ms round trip, a 50 MB file, the proxy dropping that share of data packets:

| Loss | iroh defaults (as in sendme) | Beamer |
|---|---|---|
| 1% | 156.7 s (3 Mbit/s) | **1.14 s (369 Mbit/s)** |
| 2% | 236.6 s (2 Mbit/s) | **1.18 s (356 Mbit/s)** |

The cost: on a loss-free link BBRv3 is not always faster. At 200 ms it moved 433–451 Mbit/s where Beamer's windows with Cubic reached 548–802, and on loopback it is slower too, which shows in the in-memory row below.

**In memory** (`/dev/shm`, 4 GB, 5 alternating rounds, median):

| | Transfer | Hashing before the ticket, one file | Hashing, 16-file folder |
|---|---|---|---|
| **beamer** | **4.90 s** (7.0 Gbit/s) | 1.67 s | 0.27 s |
| sendme 0.37.3 | 6.60 s (5.2 Gbit/s) | 1.50 s | 0.25 s |

sendme still hashes a single large file about 10% faster; both use iroh-blobs, and the cause isn't found yet. The SSD numbers vary a lot between runs on the same machine, depending on the page cache. An earlier run measured Beamer at 3.20 Gbit/s, but the file had just been written, so Beamer (which runs first) read it from RAM. A run on a busy machine measured 1.70. Read the table as a ranking, not exact speeds. LAN and cross-network runs are still to do (`REMOTE=user@host scripts/bench`).

## Status

Beamer is **pre-release**. The core, CLI, desktop and Android apps work end to end, with integration tests for sending, resuming, hostile file lists, the direct-only gate, all three privacy modes, LAN discovery and existing-file handling. Still to do: runs across real networks, code signing, and testing on a real Mac (macOS builds and tests pass in CI, but nobody has used the app on one yet). The plan is in [`docs/spec.md`](docs/spec.md) and [`docs/tickets/v1.md`](docs/tickets/v1.md); the design decisions are in [`docs/adr/`](docs/adr).

Not planned for v1: short word codes (they need a rendezvous server) and piping binary stdin.

## Project layout

```
crates/beamer-core   the engine: sharing, offers, transfer, resume, privacy modes (no UI)
crates/beamer-cli    the `beamer` command
crates/iroh-tor-transport  built-in Tor (arti) transport for Anonymous mode
apps/desktop         Tauri v2 + React app, desktop and Android
docs/                spec, ADRs, tickets, glossary
scripts/bench        benchmark against croc, magic-wormhole and sendme
```

```sh
cargo test --workspace                                      # core + CLI tests
cargo clippy --workspace --all-targets -- -D warnings
cd apps/desktop && pnpm install && pnpm build && pnpm lint  # desktop front end
```

## Security

Please report vulnerabilities privately; see [SECURITY.md](SECURITY.md).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your option. Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in this work, as defined in the Apache-2.0 license, is dual-licensed as above, without any additional terms or conditions.
