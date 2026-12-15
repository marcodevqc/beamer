# ADR-0003: No doubled disk usage

**Status:** accepted, verified by T02 spike · 2026-12-15

## Context
iroh-blobs' default import/export copies data into/out of its store. For 500 GB that means 1 TB of disk and twice the I/O. The docs say `ImportMode::TryReference` / `ExportMode::TryReference` reference files in place but "stores may ignore it".

## Decision
- Sender: `FsStore` in the app data dir, files added with `ImportMode::TryReference`.
- Receiver: `FsStore` at `<dest>/.beamer-partial/` (same filesystem as the destination), export with `ExportMode::TryReference` so completion is a rename.
- Ticket T02 is a spike that measures disk usage for both sides with a multi-GB file. If either side copies, we write a custom store that reads/writes the user's files directly.

## Consequences
- Sender files must not change while shared (reference mode trusts them). Hash verification on the receiver still catches it; the sender UI warns.
- `.beamer-partial/` is visible in the destination until completion; removed after export.

## Spike result (T02, 2026-12-15)
`cargo run --release -p beamer-core --example spike_disk -- <dir> 4` with iroh 1.7 / iroh-blobs 0.105, 4 GiB random file, both stores on one ext4 volume. On-disk bytes (allocated blocks):

| Step | Result |
|---|---|
| Sender import, `TryReference` | store 0.02 GiB (outboard only), file not copied |
| Receiver during transfer | `.beamer-partial/` 4.02 GiB (one copy) |
| Receiver export, `TryReference` | 0.0 s, `out.bin` 4.00 GiB, store back to 0.02 GiB: a rename, not a copy |
| Output | byte-identical to the source (`cmp`) |

Both stores honoured `TryReference`, so no custom store is needed. Peak disk = file size + ~0.5% outboard.

Throughput over localhost: 0.6 Gbit/s on the external LUKS drive vs 5.8 Gbit/s on tmpfs, so disk I/O was the limit, not iroh. T09 must benchmark on the target disk.

Not covered: destination on a different filesystem than `.beamer-partial/` (avoided by design), Windows/NTFS (check in T14 CI).
