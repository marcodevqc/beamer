//! Internal tests for packet protocol and sender.

mod user_transport;

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use anyhow::{Result, anyhow};
use bytes::Bytes;
use iroh::SecretKey;
use tokio::{
    net::{TcpListener, TcpStream},
    sync::mpsc,
};

use crate::{
    Stream, TorPacket, TorPacketSender, TorPacketService, TorStreamIo, expanded_key,
    onion_address_from_endpoint, read_tor_packet, write_tor_packet,
};

#[tokio::test]
async fn test_packet_service_roundtrip() -> Result<()> {
    let (tx, mut rx) = mpsc::channel::<TorPacket>(1);
    let service = TorPacketService::new(tx);

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let server = tokio::spawn(async move {
        let (stream, _addr) = listener.accept().await?;
        service.handle_stream(Box::new(stream)).await
    });

    let mut client = TcpStream::connect(addr).await?;
    let from = SecretKey::generate().public();
    let packet = TorPacket {
        from,
        data: Bytes::from_static(b"hello-tor-packet"),
        segment_size: Some(512),
    };
    write_tor_packet(&mut client, &packet).await?;

    // The service should deliver the packet quickly.
    let received = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .map_err(|_| anyhow!("Timed out waiting for packet"))?
        .ok_or_else(|| anyhow!("Packet channel closed"))?;

    assert_eq!(received.from, packet.from);
    assert_eq!(received.data, packet.data);
    assert_eq!(received.segment_size, packet.segment_size);

    drop(client);

    server.await??;
    Ok(())
}

#[tokio::test]
async fn test_sender_reuses_connection() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;

    let server = tokio::spawn(async move {
        let (mut stream, _peer) = listener.accept().await?;
        let mut packets = Vec::new();
        if let Some(packet) = read_tor_packet(&mut stream).await? {
            packets.push(packet);
        }
        if let Some(packet) = read_tor_packet(&mut stream).await? {
            packets.push(packet);
        }
        // Ensure no second connection is opened.
        let accept_timeout =
            tokio::time::timeout(Duration::from_millis(200), listener.accept()).await;
        assert!(accept_timeout.is_err());
        Ok::<_, anyhow::Error>(packets)
    });

    let connects = Arc::new(AtomicUsize::new(0));
    let io = Arc::new(TorStreamIo::new(
        || async { Err(std::io::Error::other("accept not used in this test")) },
        {
            let connects = connects.clone();
            move |_endpoint| {
                let connects = connects.clone();
                async move {
                    connects.fetch_add(1, Ordering::SeqCst);
                    let stream = TcpStream::connect(addr).await?;
                    Ok(Box::new(stream) as Stream)
                }
            }
        },
    ));
    let sender = TorPacketSender::new(io);

    let to = SecretKey::generate().public();
    let from = SecretKey::generate().public();
    let packet1 = TorPacket {
        from,
        data: Bytes::from_static(b"one"),
        segment_size: Some(32),
    };
    let packet2 = TorPacket {
        from,
        data: Bytes::from_static(b"two"),
        segment_size: None,
    };

    sender.send(to, &packet1).await?;
    sender.send(to, &packet2).await?;

    let packets = server.await??;
    assert_eq!(packets.len(), 2);
    assert_eq!(packets[0], packet1);
    assert_eq!(packets[1], packet2);
    assert_eq!(
        connects.load(Ordering::SeqCst),
        1,
        "expected single connection reuse"
    );

    Ok(())
}

#[test]
fn test_key_conversion() {
    // The service is hosted under this key, and peers derive its address from the endpoint id.
    let iroh_key = SecretKey::generate();
    assert_eq!(expanded_key(&iroh_key).public().to_bytes(), *iroh_key.public().as_bytes());
}

#[test]
fn test_onion_address_format() {
    let id = SecretKey::generate().public();
    let addr = onion_address_from_endpoint(id);
    assert_eq!(addr, onion_address_from_endpoint(id));
    assert!(addr.ends_with(".onion") && addr.len() == 62, "{addr}");
    assert_eq!(addr.parse::<tor_hscrypto::pk::HsId>().unwrap().as_ref(), id.as_bytes());
}

#[tokio::test]
async fn test_oversized_packet_rejected_before_allocating() {
    // flags=0, 32-byte sender id, then a length of u32::MAX: must fail without allocating 4 GB.
    let mut frame = vec![0u8; 1 + 32];
    frame.extend_from_slice(&u32::MAX.to_be_bytes());
    let err = read_tor_packet(&mut frame.as_slice()).await.unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
}
