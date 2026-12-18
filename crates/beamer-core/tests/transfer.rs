use beamer_core::transfer::{Event, OfferFile, PARTIAL_DIR, Receiver, Sender, fingerprint};
use iroh::{Endpoint, endpoint::presets};

fn pattern(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
}

async fn endpoint() -> Endpoint {
    Endpoint::bind(presets::N0).await.unwrap()
}

#[tokio::test]
async fn sends_files_and_they_arrive_identical() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    let dest = tmp.path().join("dest");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::create_dir_all(&dest).unwrap();
    // Spans many BLAKE3 chunk groups, not a multiple of 1024, plus an empty file.
    let big = pattern(5 * 1024 * 1024 + 7, 1);
    std::fs::write(src.join("movie.mkv"), &big).unwrap();
    std::fs::write(src.join("empty.txt"), b"").unwrap();

    let sender = Sender::new(endpoint().await, &tmp.path().join("sender-store")).await.unwrap();
    let share = sender.share(&[src.join("movie.mkv"), src.join("empty.txt")], false, &[]).await.unwrap();

    // The ticket survives a round trip through text, as it does when pasted.
    let ticket = share.ticket.to_string().parse().unwrap();
    let receiver = Receiver::new(endpoint().await);
    let offer = receiver.fetch_offer(ticket).await.unwrap();
    // R17: both screens show the same fingerprint of the sender's endpoint id.
    assert_eq!(fingerprint(offer.ticket.addr().id), fingerprint(share.ticket.addr().id));
    assert_eq!(fingerprint(offer.ticket.addr().id), fingerprint(sender.endpoint_id()));
    assert_eq!(
        offer.files,
        vec![
            OfferFile { name: "movie.mkv".into(), size: big.len() as u64, hash: iroh_blobs::Hash::new(&big) },
            OfferFile { name: "empty.txt".into(), size: 0, hash: iroh_blobs::Hash::new(b"") },
        ]
    );
    assert!(!dest.join(PARTIAL_DIR).exists(), "reading the offer must not touch the destination");

    let mut last = 0;
    let mut path = None;
    receiver
        .accept(&offer, &dest, |e| match e {
            Event::Progress(p) => {
                assert!(p.bytes >= last, "progress went backwards");
                last = p.bytes;
            }
            Event::Path(p) => path = Some(p),
            Event::Paused => panic!("paused without direct-only"),
        })
        .await
        .unwrap();
    let path = path.expect("the path was reported");
    assert!(path.direct, "same machine: direct path, got {path:?}");

    assert_eq!(std::fs::read(dest.join("movie.mkv")).unwrap(), big);
    assert_eq!(std::fs::read(dest.join("empty.txt")).unwrap(), b"");
    assert!(!dest.join(PARTIAL_DIR).exists(), "scratch dir is cleaned up");
    assert!(last > 0, "progress was reported");

    // The same files again are not a clash: they're already in place.
    assert_eq!(offer.existing(&dest), 0);

    drop(share);
    sender.shutdown().await.unwrap();
}

#[tokio::test]
async fn sends_a_folder_tree_with_empty_folders_and_skips_symlinks() {
    let tmp = tempfile::tempdir().unwrap();
    let trip = tmp.path().join("src/trip");
    let dest = tmp.path().join("dest");
    std::fs::create_dir_all(trip.join("day1/raw")).unwrap();
    std::fs::create_dir_all(trip.join("empty/nested")).unwrap();
    std::fs::create_dir_all(&dest).unwrap();
    let photo = pattern(300_000, 7);
    std::fs::write(trip.join("day1/raw/IMG_0001.CR3"), &photo).unwrap();
    std::fs::write(trip.join("notes.txt"), b"hello").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc/passwd", trip.join("passwords")).unwrap();
    let loose = tmp.path().join("src/readme.md");
    std::fs::write(&loose, b"# hi").unwrap();

    let sender = Sender::new(endpoint().await, &tmp.path().join("store")).await.unwrap();
    assert!(sender.share(&[], false, &[]).await.is_err());
    let share = sender.share(&[trip.clone(), loose], false, &[]).await.unwrap();

    let receiver = Receiver::new(endpoint().await);
    let offer = receiver.fetch_offer(share.ticket.clone()).await.unwrap();
    let names: Vec<_> = offer.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["trip/day1/raw/IMG_0001.CR3", "trip/notes.txt", "readme.md"]);
    assert_eq!(offer.total_size(), 300_000 + 5 + 4);
    assert!(offer.dirs.contains(&"trip/empty/nested".to_string()));
    #[cfg(unix)]
    assert_eq!(offer.skipped.iter().map(|s| s.path.as_str()).collect::<Vec<_>>(), ["trip/passwords"]);
    assert!(offer.space_needed() > offer.total_size());
    assert!(beamer_core::transfer::available_space(&dest).unwrap() > offer.space_needed());

    receiver.accept(&offer, &dest, |_| {}).await.unwrap();
    assert_eq!(std::fs::read(dest.join("trip/day1/raw/IMG_0001.CR3")).unwrap(), photo);
    assert_eq!(std::fs::read(dest.join("trip/notes.txt")).unwrap(), b"hello");
    assert_eq!(std::fs::read(dest.join("readme.md")).unwrap(), b"# hi");
    assert!(dest.join("trip/empty/nested").is_dir(), "empty folders are recreated");
    assert!(!dest.join("trip/passwords").exists(), "symlinks are never sent");
    assert!(!dest.join(PARTIAL_DIR).exists());

    drop(share);
    sender.shutdown().await.unwrap();
}

/// R9: one-time shares refuse a second receiver; keep-sharing serves both; a dropped share serves nobody.
#[tokio::test]
async fn one_time_share_refuses_a_second_receiver() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("a.bin");
    std::fs::write(&file, pattern(70_000, 3)).unwrap();
    let sender = Sender::new(endpoint().await, &tmp.path().join("store")).await.unwrap();
    let receiver = Receiver::new(endpoint().await);

    for keep_sharing in [false, true] {
        let share = sender.share(std::slice::from_ref(&file), keep_sharing, &[]).await.unwrap();
        let first = receiver.fetch_offer(share.ticket.clone()).await.unwrap();
        // A second receiver that already holds the offer, mid-way, as a leaked ticket would.
        let second = receiver.fetch_offer(share.ticket.clone()).await.unwrap();
        let dest = tempfile::tempdir().unwrap();
        receiver.accept(&first, dest.path(), |_| {}).await.unwrap();
        assert_eq!(*share.receivers_done().borrow(), 1);

        let dest2 = tempfile::tempdir().unwrap();
        let again = receiver.accept(&second, dest2.path(), |_| {}).await;
        assert_eq!(again.is_ok(), keep_sharing, "keep_sharing={keep_sharing}: {again:?}");
        if let Err(e) = again {
            eprintln!("second receiver refused: {e:#}");
        }
        assert_eq!(receiver.fetch_offer(share.ticket.clone()).await.is_ok(), keep_sharing);

        // The switch works while sharing: on reopens a finished one-time share, off closes it.
        share.set_keep_sharing(!keep_sharing);
        assert_eq!(receiver.fetch_offer(share.ticket.clone()).await.is_ok(), !keep_sharing);

        let ticket = share.ticket.clone();
        drop(share);
        assert!(receiver.fetch_offer(ticket).await.is_err(), "a closed share serves nobody");
    }
    sender.shutdown().await.unwrap();
}

/// T24: after the expiry new receivers are refused; one that already had the offer still finishes.
#[tokio::test]
async fn an_expired_share_refuses_new_receivers() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("a.bin");
    std::fs::write(&file, pattern(70_000, 4)).unwrap();
    let sender = Sender::new(endpoint().await, &tmp.path().join("store")).await.unwrap();
    let share = sender.share(std::slice::from_ref(&file), true, &[]).await.unwrap();
    share.set_expiry(Some(std::time::Duration::from_millis(500)));

    let early = Receiver::new(endpoint().await);
    let offer = early.fetch_offer(share.ticket.clone()).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(700)).await;
    let late = Receiver::new(endpoint().await);
    assert!(late.fetch_offer(share.ticket.clone()).await.is_err(), "expired: a new receiver is refused");
    let dest = tempfile::tempdir().unwrap();
    early.accept(&offer, dest.path(), |_| {}).await.expect("a receiver let in before the expiry finishes");

    share.set_expiry(None);
    assert!(late.fetch_offer(share.ticket.clone()).await.is_ok(), "clearing the expiry reopens it");
    sender.shutdown().await.unwrap();
}

/// R6/R7: direct-only passes on a direct path; a receiver that can only use the relay
/// gets data in default mode (badge says relay) and none in direct-only mode.
#[tokio::test]
#[ignore = "needs internet (n0 relays) and waits DIRECT_TIMEOUT; run with --ignored"]
async fn direct_only_refuses_the_relay() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("a.bin");
    std::fs::write(&file, pattern(200_000, 9)).unwrap();
    let sender_ep = endpoint().await;
    sender_ep.online().await;
    let sender = Sender::new(sender_ep, &tmp.path().join("store")).await.unwrap();
    let share = sender.share(std::slice::from_ref(&file), true, &[]).await.unwrap();

    let direct = Receiver::new(endpoint().await).direct_only(true);
    let offer = direct.fetch_offer(share.ticket.clone()).await.unwrap();
    let dest = tempfile::tempdir().unwrap();
    direct.accept(&offer, dest.path(), |_| {}).await.unwrap();

    let relay_only = || async { Endpoint::builder(presets::N0).clear_ip_transports().bind().await.unwrap() };
    let mut path = None;
    let dest = tempfile::tempdir().unwrap();
    let relayed = Receiver::new(relay_only().await);
    let offer = relayed.fetch_offer(share.ticket.clone()).await.unwrap();
    relayed
        .accept(&offer, dest.path(), |e| {
            if let Event::Path(p) = e {
                path = Some(p);
            }
        })
        .await
        .unwrap();
    let path = path.expect("path reported");
    assert!(!path.direct, "relay-only receiver must report a relay path: {path:?}");
    eprintln!("relay path: {path:?}");

    let started = std::time::Instant::now();
    let err = Receiver::new(relay_only().await)
        .direct_only(true)
        .fetch_offer(share.ticket.clone())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("no direct path"), "{err:#}");
    assert!(started.elapsed() >= beamer_core::transfer::DIRECT_TIMEOUT);

    drop(share);
    sender.shutdown().await.unwrap();
}

/// A modified sender can put anything in the list; the receiver must refuse before touching the disk.
#[tokio::test]
async fn refuses_a_hostile_file_list() {
    use beamer_core::manifest::{MANIFEST_NAME, Manifest};
    use iroh_blobs::{BlobFormat, BlobsProtocol, format::collection::Collection, store::mem::MemStore, ticket::BlobTicket};

    let store = MemStore::new();
    let data = store.add_bytes(b"pwned".to_vec()).await.unwrap();
    let manifest = store.add_bytes(serde_json::to_vec(&Manifest::default()).unwrap()).await.unwrap();
    let cases = [
        vec![("../../.bashrc", data.hash)],
        vec![("C:\\Windows\\evil.dll", data.hash)],
        vec![("a.txt", data.hash), ("A.TXT", data.hash)],
    ];
    let router = iroh::protocol::Router::builder(endpoint().await)
        .accept(iroh_blobs::ALPN, BlobsProtocol::new(&store, None))
        .spawn();
    let receiver = Receiver::new(endpoint().await);
    let dest = tempfile::tempdir().unwrap();

    for case in cases {
        let mut collection: Collection = case.iter().map(|(n, h)| (n.to_string(), *h)).collect();
        collection.push(MANIFEST_NAME.into(), manifest.hash);
        let root = collection.store(&store).await.unwrap();
        let ticket = BlobTicket::new(router.endpoint().addr(), root.hash(), BlobFormat::HashSeq);
        let err = receiver.fetch_offer(ticket).await.expect_err(&format!("{case:?} must be refused"));
        eprintln!("refused {case:?}: {err:#}");
    }
    assert_eq!(std::fs::read_dir(dest.path()).unwrap().count(), 0, "nothing written");
    router.shutdown().await.unwrap();
}

/// The sharing screen's "Receiver connected" must clear when the receiver leaves without downloading.
#[tokio::test]
async fn receiver_leaving_clears_connected() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("a.bin");
    std::fs::write(&file, pattern(70_000, 4)).unwrap();
    let sender = Sender::new(endpoint().await, &tmp.path().join("store")).await.unwrap();
    let share = sender.share(std::slice::from_ref(&file), false, &[]).await.unwrap();
    let mut connected = share.receiver_connected();

    let ep = endpoint().await;
    let offer = Receiver::new(ep.clone()).fetch_offer(share.ticket.clone()).await.unwrap();
    let wait = |c: &mut tokio::sync::watch::Receiver<bool>, want: bool| {
        let mut c = c.clone();
        async move { tokio::time::timeout(std::time::Duration::from_secs(5), c.wait_for(|on| *on == want)).await.is_ok() }
    };
    assert!(wait(&mut connected, true).await, "reading the offer shows a connected receiver");
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(*connected.borrow(), "still connected while the offer is open");
    drop(offer);
    assert!(wait(&mut connected, false).await, "receiver left: still shown as connected");
    drop(share);
    sender.shutdown().await.unwrap();
}

/// Text shares (croc/wormhole `--text`): read with the offer, never written to disk, close a one-time share.
#[tokio::test]
async fn text_share_arrives_with_the_offer() {
    let tmp = tempfile::tempdir().unwrap();
    let sender = Sender::new(endpoint().await, &tmp.path().join("store")).await.unwrap();
    assert!(sender.share_text("  \n".into(), false).await.is_err(), "empty text");
    assert!(sender.share_text("x".repeat(beamer_core::manifest::MAX_TEXT_BYTES + 1), false).await.is_err());

    let message = "wifi: hunter2 ✓\nline two".to_string();
    let share = sender.share_text(message.clone(), false).await.unwrap();
    let receiver = Receiver::new(endpoint().await);
    let offer = receiver.fetch_offer(share.ticket.clone()).await.unwrap();
    assert_eq!(offer.text.as_deref(), Some(message.as_str()));
    assert!(offer.files.is_empty() && offer.dirs.is_empty());
    assert!(receiver.accept(&offer, tmp.path(), |_| {}).await.is_err(), "nothing to save");

    assert_eq!(receiver.take_text(&offer).await.unwrap(), message);
    assert_eq!(*share.receivers_done().borrow(), 1);
    assert!(receiver.fetch_offer(share.ticket.clone()).await.is_err(), "one-time: closed after reading");

    // A file share has no text to take.
    std::fs::write(tmp.path().join("a.txt"), b"a").unwrap();
    let files = sender.share(&[tmp.path().join("a.txt")], false, &[]).await.unwrap();
    let offer = receiver.fetch_offer(files.ticket.clone()).await.unwrap();
    assert!(offer.text.is_none());
    assert!(receiver.take_text(&offer).await.is_err());
}

/// A file already in the destination: refuse (default), replace it, or keep both.
#[tokio::test]
async fn existing_files_refuse_replace_or_keep_both() {
    use beamer_core::transfer::OnClash;
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    std::fs::create_dir_all(src.join("docs")).unwrap();
    std::fs::write(src.join("docs/a.txt"), b"new").unwrap();
    std::fs::write(src.join("docs/b.txt"), b"bee").unwrap();
    let sender = Sender::new(endpoint().await, &tmp.path().join("store")).await.unwrap();
    let share = sender.share(&[src.join("docs")], true, &[]).await.unwrap();
    let receiver = Receiver::new(endpoint().await);
    let offer = receiver.fetch_offer(share.ticket.clone()).await.unwrap();

    let old = |name: &str| {
        let dest = tmp.path().join(name);
        std::fs::create_dir_all(dest.join("docs")).unwrap();
        std::fs::write(dest.join("docs/a.txt"), b"old").unwrap();
        dest
    };
    let read = |p: std::path::PathBuf| std::fs::read_to_string(p).unwrap();

    let refuse = old("refuse");
    assert_eq!(offer.existing(&refuse), 1);
    let err = receiver.accept(&offer, &refuse, |_| {}).await.unwrap_err();
    assert!(err.to_string().contains("already exists"), "{err}");
    assert_eq!(read(refuse.join("docs/a.txt")), "old");
    assert!(!refuse.join("docs/b.txt").exists(), "nothing written");
    assert!(!refuse.join(PARTIAL_DIR).exists(), "no scratch folder left behind");

    let replace = old("replace");
    receiver.clone().on_clash(OnClash::Replace).accept(&offer, &replace, |_| {}).await.unwrap();
    assert_eq!(read(replace.join("docs/a.txt")), "new");
    assert_eq!(read(replace.join("docs/b.txt")), "bee");

    let both = old("both");
    receiver.clone().on_clash(OnClash::KeepBoth).accept(&offer, &both, |_| {}).await.unwrap();
    assert_eq!(read(both.join("docs/a.txt")), "old");
    assert_eq!(read(both.join("docs/a (1).txt")), "new");
    assert_eq!(read(both.join("docs/b.txt")), "bee");

    // Replace never removes a folder.
    let folder = tmp.path().join("folder");
    std::fs::create_dir_all(folder.join("docs/a.txt")).unwrap();
    let err = receiver.clone().on_clash(OnClash::Replace).accept(&offer, &folder, |_| {}).await.unwrap_err();
    assert!(err.to_string().contains("is a folder"), "{err}");
}

/// A path that resolves into `.beamer-partial` through an alias (here a symlink in dest; on Windows
/// an 8.3 short name) is refused before anything is written.
#[cfg(unix)]
#[tokio::test]
async fn aliases_of_the_scratch_folder_are_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src");
    std::fs::create_dir_all(src.join("link")).unwrap();
    std::fs::write(src.join("link/blobs.db"), b"evil").unwrap();
    let dest = tmp.path().join("dest");
    std::fs::create_dir_all(dest.join(PARTIAL_DIR)).unwrap();
    std::fs::write(dest.join(PARTIAL_DIR).join("keep"), b"verified data").unwrap();
    std::os::unix::fs::symlink(dest.join(PARTIAL_DIR), dest.join("link")).unwrap();

    let sender = Sender::new(endpoint().await, &tmp.path().join("store")).await.unwrap();
    let share = sender.share(&[src.join("link")], false, &[]).await.unwrap();
    let receiver = Receiver::new(endpoint().await);
    let offer = receiver.fetch_offer(share.ticket.clone()).await.unwrap();
    let err = receiver.accept(&offer, &dest, |_| {}).await.unwrap_err();
    assert!(err.to_string().contains("scratch folder"), "{err}");
    assert!(!dest.join(PARTIAL_DIR).join("blobs.db").exists());
    assert_eq!(std::fs::read(dest.join(PARTIAL_DIR).join("keep")).unwrap(), b"verified data", "a resume's data stays");
}

/// Checked before any data moves: an identical file is left in place (what a resume after an
/// interrupted move finds), a link can't lead out of dest, a file can't sit where a folder goes.
#[cfg(unix)]
#[tokio::test]
async fn in_place_files_links_out_and_files_in_the_way() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("docs");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("a.txt"), b"same").unwrap();
    std::fs::write(src.join("b.txt"), b"new").unwrap();
    let sender = Sender::new(endpoint().await, &tmp.path().join("store")).await.unwrap();
    let share = sender.share(&[src], true, &[]).await.unwrap();
    let receiver = Receiver::new(endpoint().await);
    let offer = receiver.fetch_offer(share.ticket.clone()).await.unwrap();

    // Identical a.txt: not a clash, kept; b.txt still arrives under the default Refuse.
    let resumed = tmp.path().join("resumed");
    std::fs::create_dir_all(resumed.join("docs")).unwrap();
    std::fs::write(resumed.join("docs/a.txt"), b"same").unwrap();
    assert_eq!(offer.existing(&resumed), 0);
    let mut total = None;
    receiver
        .accept(&offer, &resumed, |e| {
            if let Event::Progress(p) = e {
                total = Some(p.total);
            }
        })
        .await
        .unwrap();
    assert_eq!(total, Some(7), "everything is fetched: skipping a.txt would tell the sender it's here");
    assert_eq!(std::fs::read(resumed.join("docs/b.txt")).unwrap(), b"new");
    assert!(!resumed.join("docs/a (1).txt").exists());

    // Same size, other content: still a clash.
    let other = tmp.path().join("other");
    std::fs::create_dir_all(other.join("docs")).unwrap();
    std::fs::write(other.join("docs/a.txt"), b"diff").unwrap();
    assert_eq!(offer.existing(&other), 1);

    // dest/docs is a link to a folder outside dest.
    let outside = tmp.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    let linked = tmp.path().join("linked");
    std::fs::create_dir_all(&linked).unwrap();
    std::os::unix::fs::symlink(&outside, linked.join("docs")).unwrap();
    let err = receiver.accept(&offer, &linked, |_| {}).await.unwrap_err();
    assert!(err.to_string().contains("leads outside"), "{err}");
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);

    // dest/docs is a file.
    let blocked = tmp.path().join("blocked");
    std::fs::create_dir_all(&blocked).unwrap();
    std::fs::write(blocked.join("docs"), b"x").unwrap();
    let err = receiver.accept(&offer, &blocked, |_| {}).await.unwrap_err();
    assert!(err.to_string().contains("needs a folder"), "{err}");
    assert!(!blocked.join(PARTIAL_DIR).exists(), "refused before anything was downloaded");
}

/// T27: with stripping on, a photo arrives without its metadata and with the same image data; other
/// files and the sender's original are untouched.
#[tokio::test]
async fn stripped_photo_arrives_without_metadata() {
    use img_parts::{Bytes, ImageEXIF, jpeg::Jpeg};
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path().join("dest");
    std::fs::create_dir(&dest).unwrap();
    let clean = Bytes::from_static(include_bytes!("fixtures/photo.jpg"));
    let mut jpeg = Jpeg::from_bytes(clean.clone()).unwrap();
    jpeg.set_exif(Some(Bytes::from_static(b"II*\0\x08\0\0\0\0\0\0\0\0\0GPS 45.50N 73.56W")));
    let tagged = jpeg.encoder().bytes();
    // Named .bin: photos are found by content, not name.
    std::fs::write(tmp.path().join("holiday.bin"), &tagged).unwrap();
    std::fs::write(tmp.path().join("notes.txt"), b"GPS 45.50N 73.56W").unwrap();

    let sender = Sender::new(endpoint().await, &tmp.path().join("store")).await.unwrap();
    sender.set_strip_metadata(true);
    let share = sender.share(&[tmp.path().join("holiday.bin"), tmp.path().join("notes.txt")], false, &[]).await.unwrap();
    let receiver = Receiver::new(endpoint().await);
    let offer = receiver.fetch_offer(share.ticket.clone()).await.unwrap();
    receiver.accept(&offer, &dest, |_| {}).await.unwrap();

    let got = std::fs::read(dest.join("holiday.bin")).unwrap();
    assert!(!got.windows(6).any(|w| w == b"45.50N"), "the location arrived");
    assert_eq!(Jpeg::from_bytes(got.into()).unwrap().segments(), Jpeg::from_bytes(clean).unwrap().segments());
    assert_eq!(std::fs::read(dest.join("notes.txt")).unwrap(), b"GPS 45.50N 73.56W", "not a photo: sent as is");
    assert_eq!(std::fs::read(tmp.path().join("holiday.bin")).unwrap(), tagged, "the original was changed");
}
