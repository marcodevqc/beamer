//! T15 / R16: every Beamer connection negotiates the post-quantum hybrid key exchange.

use beamer_core::{
    net::{self, Net},
    transfer::Sender,
};

#[tokio::test]
async fn handshake_is_post_quantum_hybrid() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("a.txt"), b"hi").unwrap();
    let sender = Sender::new(net::bind(&Net::default()).await.unwrap(), &tmp.path().join("store")).await.unwrap();
    let share = sender.share(&[tmp.path().join("a.txt")], false, &[]).await.unwrap();

    let receiver = net::bind(&Net::default()).await.unwrap();
    let conn = receiver.connect(share.ticket.addr().clone(), iroh_blobs::ALPN).await.unwrap();
    let data = conn.handshake_data().expect("handshake finished");
    let data = data.downcast::<noq::crypto::rustls::HandshakeData>().expect("rustls session");
    assert_eq!(data.negotiated_key_exchange_group, Some(rustls::NamedGroup::X25519MLKEM768));
}
