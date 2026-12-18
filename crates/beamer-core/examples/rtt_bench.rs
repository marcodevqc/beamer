//! Throughput at a given round-trip time, which loopback hides (its RTT is ~0).
//! The receiver dials a UDP proxy that delays every packet by RTT/2 each way; no root, no netem.
//!
//! cargo run --release -p beamer-core --example rtt_bench -- <file> <rtt_ms> [beamer|iroh|cubic] [loss_%]
//! `iroh` uses iroh's default QUIC settings instead of Beamer's; `cubic` is Beamer's with QUIC's default
//! congestion control instead of BBRv3. `loss_%` drops that share of the data packets (deterministic, so runs compare).

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use beamer_core::net;
use beamer_core::transfer::{BlobTicket, Receiver, Sender};
use iroh::endpoint::presets;
use iroh::{Endpoint, EndpointAddr};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until};

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let file = PathBuf::from(args.get(1).context("usage: rtt_bench <file> <rtt_ms> [iroh]")?);
    let rtt: u64 = args.get(2).context("missing rtt_ms")?.parse()?;
    let variant = args.get(3).map_or("beamer", String::as_str);
    let loss: f64 = args.get(4).map_or(Ok(0.0), |l| l.parse())?;
    // Sender on IPv6 only, receiver on IPv4 only: the receiver can't reach any address the sender
    // advertises (hole punching would find a way around the proxy), so the IPv4 proxy is the only bridge.
    let bind = |at: &'static str| async move {
        let b = Endpoint::builder(presets::Minimal).clear_ip_transports().bind_addr(at)?;
        let b = match variant {
            "iroh" => b,
            "cubic" => b.transport_config(net::transport_builder().build()),
            _ => b.transport_config(net::transport_config()),
        };
        anyhow::Ok(b.bind().await?)
    };

    let tmp = tempfile::tempdir_in(file.parent().unwrap_or(&PathBuf::from(".")))?;
    let sender = Sender::new(bind("[::1]:0").await?, &tmp.path().join("store")).await?;
    let share = sender.share(std::slice::from_ref(&file), false, &[]).await?;
    let port = share.ticket.addr().ip_addrs().next().context("sender has no IP address")?.port();
    let through = Arc::new(AtomicU64::new(0));
    let front = proxy(SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, port)), Duration::from_millis(rtt / 2), loss, through.clone()).await?;
    let addr = EndpointAddr::new(share.ticket.addr().id).with_ip_addr(front);
    let ticket = BlobTicket::new(addr, share.ticket.hash(), share.ticket.format());

    let receiver = Receiver::new(bind("127.0.0.1:0").await?);
    let offer = receiver.fetch_offer(ticket).await?;
    let dest = tmp.path().join("dest");
    std::fs::create_dir(&dest)?;
    let start = Instant::now();
    receiver.accept(&offer, &dest, |_| {}).await?;
    let secs = start.elapsed().as_secs_f64();
    let size = offer.total_size();
    let via = through.load(Ordering::Relaxed) as f64 / size as f64;
    // Under 100% means a path around the proxy carried data and the RTT wasn't applied.
    println!(
        "rtt {rtt:>3} ms  loss {loss:>4}%  {variant:<6} {secs:6.2} s  {:6.0} Mbit/s  via proxy {:.0}%",
        size as f64 * 8.0 / secs / 1e6,
        via * 100.0
    );
    drop(share);
    sender.shutdown().await?;
    Ok(())
}

/// Forwards UDP between one client and `upstream`, holding each packet for `delay`. Returns the client-facing address.
async fn proxy(upstream: SocketAddr, delay: Duration, loss: f64, through: Arc<AtomicU64>) -> Result<SocketAddr> {
    let front = Arc::new(UdpSocket::bind("127.0.0.1:0").await?);
    let back = Arc::new(UdpSocket::bind("[::1]:0").await?);
    back.connect(upstream).await?;
    let client = Arc::new(Mutex::new(None::<SocketAddr>));
    let (up_tx, mut up_rx) = mpsc::unbounded_channel::<(Instant, Vec<u8>)>();
    let (down_tx, mut down_rx) = mpsc::unbounded_channel::<(Instant, Vec<u8>)>();
    let (f, c) = (front.clone(), client.clone());
    tokio::spawn(async move {
        let mut buf = vec![0; 65536];
        while let Ok((n, from)) = f.recv_from(&mut buf).await {
            *c.lock().unwrap() = Some(from);
            let _ = up_tx.send((Instant::now() + delay, buf[..n].to_vec()));
        }
    });
    let b = back.clone();
    tokio::spawn(async move {
        while let Some((at, p)) = up_rx.recv().await {
            sleep_until(at).await;
            let _ = b.send(&p).await;
        }
    });
    let b = back.clone();
    tokio::spawn(async move {
        let mut buf = vec![0; 65536];
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        while let Ok(n) = b.recv(&mut buf).await {
            through.fetch_add(n as u64, Ordering::Relaxed);
            // xorshift: same drops every run. Only big (data) packets, so the handshake isn't what's measured.
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            if n > 1000 && (seed % 10_000) as f64 / 100.0 < loss {
                continue;
            }
            let _ = down_tx.send((Instant::now() + delay, buf[..n].to_vec()));
        }
    });
    let (f, c) = (front.clone(), client);
    tokio::spawn(async move {
        while let Some((at, p)) = down_rx.recv().await {
            sleep_until(at).await;
            let to = *c.lock().unwrap();
            if let Some(to) = to {
                let _ = f.send_to(&p, to).await;
            }
        }
    });
    Ok(front.local_addr()?)
}
