//! T19: Anonymous mode, both sides through Tor onion services. Needs a running `tor` with
//! `--ControlPort 9051 --CookieAuthentication 0` (and SOCKS on 9050), and the `tor` feature:
//!   cargo test -p beamer-core --features tor --test tor -- --ignored --nocapture
#![cfg(feature = "tor")]

use std::time::Instant;

use beamer_core::net::{self, Mode, Net};
use beamer_core::transfer::{Event, Receiver, Sender};

#[tokio::test]
#[ignore]
async fn anonymous_transfer_through_tor() {
    let tmp = tempfile::tempdir().unwrap();
    let size = 20_000_000usize;
    let data: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
    std::fs::write(tmp.path().join("a.bin"), &data).unwrap();
    let dest = tmp.path().join("dest");
    std::fs::create_dir(&dest).unwrap();

    let anon = Net { mode: Mode::Anonymous, ..Net::default() };
    let sender = Sender::new(net::bind(&anon).await.unwrap(), &tmp.path().join("store")).await.unwrap();
    let share = sender.share(&[tmp.path().join("a.bin")], false, &[]).await.unwrap();
    let addr = share.ticket.addr();
    assert_eq!(Mode::of(addr), Mode::Anonymous);
    assert_eq!(addr.ip_addrs().count() + addr.relay_urls().count(), 0, "only the onion address: {addr:?}");

    let receiver = Receiver::new(net::bind(&anon).await.unwrap());
    let started = Instant::now();
    let offer = receiver.fetch_offer(share.ticket.clone()).await.unwrap();
    assert_eq!(offer.mode(), Mode::Anonymous);
    let offer_took = started.elapsed();
    let started = Instant::now();
    let mut direct = false;
    receiver.accept(&offer, &dest, |e| direct |= matches!(e, Event::Path(p) if p.direct)).await.unwrap();
    let took = started.elapsed().as_secs_f64();
    assert!(!direct);
    assert_eq!(std::fs::read(dest.join("a.bin")).unwrap(), data);
    eprintln!("tor: offer in {offer_took:.1?}, {size} B in {took:.1} s = {:.2} MB/s", size as f64 / took / 1e6);
}

#[tokio::test]
async fn no_tor_daemon_gives_setup_help_and_no_fallback() {
    let net = Net { mode: Mode::Anonymous, tor_control_port: Some(1), ..Net::default() };
    let err = net::bind(&net).await.unwrap_err().to_string();
    assert!(err.contains("needs the Tor daemon") && err.contains("127.0.0.1:1"), "{err}");
}
