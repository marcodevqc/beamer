//! T16 / T17: Private mode keeps the sender's IP out of the ticket and the data on the relay;
//! a user's own relay replaces n0's. Runs against an in-process relay (self-signed cert).

use beamer_core::net::{self, Mode, Net, RELAY_TIMEOUT};
use beamer_core::transfer::{Event, Receiver, Sender};
use iroh::{Endpoint, RelayUrl, tls::CaTlsConfig};

async fn bind(mode: Mode, relay: &RelayUrl) -> Endpoint {
    let net = Net { mode, relay: Some(relay.clone()), ..Net::default() };
    net::bind_with(&net, |b| b.ca_tls_config(CaTlsConfig::insecure_skip_verify())).await.unwrap()
}

#[tokio::test]
async fn private_share_has_no_ip_in_the_ticket_and_never_goes_direct() {
    let (_map, relay, _server) = iroh::test_utils::run_relay_server().await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let data: Vec<u8> = (0..3_000_000u32).map(|i| i as u8).collect();
    std::fs::write(tmp.path().join("secret.bin"), &data).unwrap();
    let dest = tmp.path().join("dest");
    std::fs::create_dir(&dest).unwrap();

    let sender = Sender::new(bind(Mode::Private, &relay).await, &tmp.path().join("store")).await.unwrap();
    let share = sender.share(&[tmp.path().join("secret.bin")], false, &[]).await.unwrap();
    let addr = share.ticket.addr();
    assert_eq!(addr.ip_addrs().count(), 0, "a Private ticket holds no IP: {addr:?}");
    assert_eq!(addr.relay_urls().collect::<Vec<_>>(), vec![&relay], "it holds the relay instead");
    assert_eq!(Mode::of(addr), Mode::Private);

    let receiver = Receiver::new(bind(Mode::of(addr), &relay).await);
    let offer = receiver.fetch_offer(share.ticket.to_string().parse().unwrap()).await.unwrap();
    assert_eq!(offer.mode(), Mode::Private);
    let mut paths = vec![];
    receiver
        .accept(&offer, &dest, |e| {
            if let Event::Path(p) = e {
                paths.push(p)
            }
        })
        .await
        .unwrap();
    assert!(!paths.is_empty(), "the path was reported");
    assert!(paths.iter().all(|p| !p.direct), "a Private transfer never takes a direct path: {paths:?}");
    assert_eq!(std::fs::read(dest.join("secret.bin")).unwrap(), data);
}

#[tokio::test]
async fn a_private_ticket_is_refused_by_an_endpoint_that_could_go_direct() {
    let (_map, relay, _server) = iroh::test_utils::run_relay_server().await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.txt"), b"a").unwrap();
    let sender = Sender::new(bind(Mode::Private, &relay).await, &tmp.path().join("store")).await.unwrap();
    let share = sender.share(&[tmp.path().join("a.txt")], false, &[]).await.unwrap();

    let fast = Receiver::new(bind(Mode::Fast, &relay).await);
    let err = fast.fetch_offer(share.ticket.clone()).await.unwrap_err();
    assert!(err.to_string().contains("Private"), "{err}");

    // Direct-only can't be met by a Private share: say so now instead of waiting 30 s for a direct path.
    let direct_only = Receiver::new(bind(Mode::Private, &relay).await).direct_only(true);
    let err = direct_only.fetch_offer(share.ticket.clone()).await.unwrap_err();
    assert!(err.to_string().contains("Turn off direct-only"), "{err}");
}

/// T23: the receiver needn't know the sender's own relay; the ticket names it.
#[tokio::test]
async fn a_receiver_on_another_relay_reaches_the_senders_own_relay() {
    let (_m1, theirs, _s1) = iroh::test_utils::run_relay_server().await.unwrap();
    let (_m2, ours, _s2) = iroh::test_utils::run_relay_server().await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.txt"), b"hello").unwrap();
    let dest = tmp.path().join("dest");
    std::fs::create_dir(&dest).unwrap();
    let sender = Sender::new(bind(Mode::Private, &theirs).await, &tmp.path().join("store")).await.unwrap();
    let share = sender.share(&[tmp.path().join("a.txt")], false, &[]).await.unwrap();

    let receiver = Receiver::new(bind(Mode::Private, &ours).await);
    let offer = receiver.fetch_offer(share.ticket.clone()).await.unwrap();
    receiver.accept(&offer, &dest, |_| {}).await.unwrap();
    assert_eq!(std::fs::read(dest.join("a.txt")).unwrap(), b"hello");
}

#[tokio::test]
async fn a_fast_ticket_reads_as_fast() {
    let (_map, relay, _server) = iroh::test_utils::run_relay_server().await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.txt"), b"a").unwrap();
    let sender = Sender::new(bind(Mode::Fast, &relay).await, &tmp.path().join("store")).await.unwrap();
    let share = sender.share(&[tmp.path().join("a.txt")], false, &[]).await.unwrap();
    assert!(share.ticket.addr().ip_addrs().count() > 0);
    assert_eq!(Mode::of(share.ticket.addr()), Mode::Fast);
}

/// T26: on the local network a Fast receiver finds the sender by mDNS: here the ticket's only address
/// is stale (the sender moved, say) and no relay is running.
// shortcut: macOS Local Network privacy blocks multicast until a user allows it, which a CI runner can't;
// unverified on a real Mac until someone runs it there.
#[cfg_attr(target_os = "macos", ignore = "macOS Local Network privacy blocks mDNS without a user prompt")]
#[tokio::test]
async fn fast_mode_finds_the_sender_on_the_lan() {
    let lan_only = |b: iroh::endpoint::Builder| b.relay_mode(iroh::RelayMode::Disabled);
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.txt"), b"lan").unwrap();
    let dest = tmp.path().join("dest");
    std::fs::create_dir(&dest).unwrap();
    let sender = Sender::new(net::bind_with(&Net { announce: true, ..Net::default() }, lan_only).await.unwrap(), &tmp.path().join("store")).await.unwrap();
    let share = sender.share(&[tmp.path().join("a.txt")], false, &[]).await.unwrap();
    let stale = iroh::EndpointAddr::new(share.ticket.addr().id).with_ip_addr("192.0.2.1:9".parse().unwrap());
    let bare = beamer_core::transfer::BlobTicket::new(
        stale,
        share.ticket.hash(),
        share.ticket.format(),
    );

    let receiver = Receiver::new(net::bind_with(&Net::default(), lan_only).await.unwrap());
    let offer = tokio::time::timeout(std::time::Duration::from_secs(20), receiver.fetch_offer(bare)).await.unwrap().unwrap();
    receiver.accept(&offer, &dest, |_| {}).await.unwrap();
    assert_eq!(std::fs::read(dest.join("a.txt")).unwrap(), b"lan");
}

/// T17: an own relay that isn't there fails at bind, naming the relay.
#[tokio::test]
async fn an_unreachable_own_relay_errors_clearly() {
    let dead: RelayUrl = "https://127.0.0.1:9/".parse().unwrap();
    let net = Net { mode: Mode::Private, relay: Some(dead), ..Net::default() };
    let started = std::time::Instant::now();
    let err = net::bind(&net).await.unwrap_err();
    assert!(err.to_string().contains("can't reach the relay https://127.0.0.1:9/"), "{err}");
    assert!(started.elapsed() < RELAY_TIMEOUT + std::time::Duration::from_secs(5));
}

#[test]
fn own_relay_must_be_https() {
    assert_eq!(net::parse_relay(" https://relay.example.com ").unwrap().as_str(), "https://relay.example.com/");
    for bad in ["http://relay.example.com", "relay.example.com", "ftp://x", "https://", ""] {
        assert!(net::parse_relay(bad).is_err(), "{bad} accepted");
    }
}

/// Over the public n0 relays: needs internet.
#[tokio::test]
#[ignore]
async fn private_transfer_over_the_n0_relay() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.bin"), vec![7u8; 1_000_000]).unwrap();
    let dest = tmp.path().join("dest");
    std::fs::create_dir(&dest).unwrap();
    let private = Net { mode: Mode::Private, ..Net::default() };
    let sender = Sender::new(net::bind(&private).await.unwrap(), &tmp.path().join("store")).await.unwrap();
    let share = sender.share(&[tmp.path().join("a.bin")], false, &[]).await.unwrap();
    assert_eq!(share.ticket.addr().ip_addrs().count(), 0);
    let receiver = Receiver::new(net::bind(&private).await.unwrap());
    let offer = receiver.fetch_offer(share.ticket.clone()).await.unwrap();
    let mut direct = false;
    receiver.accept(&offer, &dest, |e| direct |= matches!(e, Event::Path(p) if p.direct)).await.unwrap();
    assert!(!direct);
    assert_eq!(std::fs::read(dest.join("a.bin")).unwrap().len(), 1_000_000);
}
