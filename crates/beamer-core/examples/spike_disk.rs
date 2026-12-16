//! T02 spike (ADR-0003): does iroh-blobs send a big file without copying it on either side?
//! Usage: cargo run --release -p beamer-core --example spike_disk -- <work-dir> [GiB]

use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Instant;

use iroh::{Endpoint, endpoint::presets, protocol::Router};
use iroh_blobs::api::blobs::{AddPathOptions, ExportMode, ExportOptions, ImportMode};
use iroh_blobs::{BlobFormat, BlobsProtocol, store::fs::FsStore};

/// Bytes actually allocated on disk (sparse-aware), recursively.
fn on_disk(p: &Path) -> u64 {
    let Ok(md) = std::fs::symlink_metadata(p) else { return 0 };
    if md.is_dir() {
        std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| on_disk(&e.path())).sum()).unwrap_or(0)
    } else {
        #[cfg(unix)]
        return md.blocks() * 512;
        // shortcut: the spike measures on Linux; elsewhere it counts logical size, not allocated blocks.
        #[cfg(not(unix))]
        return md.len();
    }
}

fn gib(b: u64) -> String {
    format!("{:.2} GiB", b as f64 / (1u64 << 30) as f64)
}

fn write_random(path: &Path, bytes: u64) -> std::io::Result<()> {
    let mut f = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(path)?);
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut buf = vec![0u8; 1 << 20];
    for _ in 0..bytes / buf.len() as u64 {
        for chunk in buf.as_chunks_mut::<8>().0 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            chunk.copy_from_slice(&x.to_le_bytes());
        }
        f.write_all(&buf)?;
    }
    f.flush()
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    // iroh-blobs import/export require absolute paths.
    let root = std::path::absolute(args.next().unwrap_or_else(|| "target/spike".into()))?;
    let size_gib: u64 = args.next().map(|s| s.parse()).transpose()?.unwrap_or(1);
    let src = root.join("src.bin");
    let dest = root.join("dest");
    let send_store_dir = root.join("sender-store");
    let recv_store_dir = dest.join(".beamer-partial");
    let out = dest.join("out.bin");
    for d in [&send_store_dir, &dest] {
        let _ = std::fs::remove_dir_all(d);
    }
    std::fs::create_dir_all(&dest)?;

    if std::fs::metadata(&src).map(|m| m.len()) .ok() != Some(size_gib << 30) {
        println!("writing {size_gib} GiB of random data to {}", src.display());
        write_random(&src, size_gib << 30)?;
    }
    println!("source file:            {}", gib(on_disk(&src)));

    // Sender: import by reference.
    let send_store = FsStore::load(&send_store_dir).await?;
    let t = Instant::now();
    let tag = send_store
        .blobs()
        .add_path_with_opts(AddPathOptions { path: src.clone(), format: BlobFormat::Raw, mode: ImportMode::TryReference })
        .await?;
    println!("sender import:          {:.1}s, sender store on disk {}", t.elapsed().as_secs_f64(), gib(on_disk(&send_store_dir)));

    let send_ep = Endpoint::bind(presets::N0).await?;
    let router = Router::builder(send_ep).accept(iroh_blobs::ALPN, BlobsProtocol::new(&send_store, None)).spawn();
    let addr = router.endpoint().addr();

    // Receiver: store inside the destination's filesystem, then export by reference.
    let recv_store = FsStore::load(&recv_store_dir).await?;
    let recv_ep = Endpoint::bind(presets::N0).await?;
    let conn = recv_ep.connect(addr, iroh_blobs::ALPN).await?;
    let t = Instant::now();
    recv_store.remote().fetch(conn, tag.hash_and_format()).complete().await?;
    let secs = t.elapsed().as_secs_f64();
    println!(
        "transfer (localhost):   {secs:.1}s = {:.2} Gbit/s, receiver store on disk {}",
        (size_gib << 30) as f64 * 8.0 / secs / 1e9,
        gib(on_disk(&recv_store_dir))
    );

    let t = Instant::now();
    recv_store
        .blobs()
        .export_with_opts(ExportOptions { hash: tag.hash, mode: ExportMode::TryReference, target: out.clone() })
        .await?;
    println!(
        "receiver export:        {:.1}s, out.bin {}, store {}, dest total {}",
        t.elapsed().as_secs_f64(),
        gib(on_disk(&out)),
        gib(on_disk(&recv_store_dir)),
        gib(on_disk(&dest))
    );
    anyhow::ensure!(std::fs::metadata(&out)?.len() == size_gib << 30, "exported size mismatch");

    router.shutdown().await?;
    // shortcut: shutdown errors are ignored here; the measurements above are the point of the spike.
    let _ = recv_store.shutdown().await;
    let _ = send_store.shutdown().await;
    Ok(())
}
