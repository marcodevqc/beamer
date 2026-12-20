//! T05: a receiver killed mid-transfer resumes without re-downloading verified data.
//! The receiver runs in a child process (this test binary re-run on `child_receiver`) so it can be
//! SIGKILLed: no destructors, no store shutdown, like a crash or a pulled power cord minus the page cache.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use beamer_core::transfer::{Event, PARTIAL_DIR, Receiver, Sender};
use iroh::{Endpoint, endpoint::presets};

const SIZE: usize = 64 << 20;
const CHILD_TICKET: &str = "BEAMER_TEST_TICKET";
const CHILD_DEST: &str = "BEAMER_TEST_DEST";
const HALF: &str = "beamer-test-half";

fn pattern(len: usize) -> Vec<u8> {
    let mut x: u64 = 0x2545_F491_4F6C_DD1D;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

/// Not a real test on its own: a no-op unless the parent test runs it as the child receiver.
#[tokio::test(flavor = "multi_thread")]
async fn child_receiver() {
    let (Ok(ticket), Ok(dest)) = (std::env::var(CHILD_TICKET), std::env::var(CHILD_DEST)) else { return };
    let receiver = Receiver::new(Endpoint::bind(presets::N0).await.unwrap());
    let offer = receiver.fetch_offer(ticket.parse().unwrap()).await.unwrap();
    let mut said = false;
    receiver
        .accept(&offer, &PathBuf::from(dest), |e| {
            if let Event::Progress(p) = e
                && !said
                && p.bytes > p.total / 2
            {
                said = true;
                println!("{HALF} {}", p.bytes);
                // Hold the download here until the parent kills us.
                std::thread::sleep(std::time::Duration::from_secs(120));
            }
        })
        .await
        .unwrap();
    panic!("child should have been killed before finishing");
}

#[tokio::test(flavor = "multi_thread")]
async fn resumes_after_the_receiver_is_killed() {
    if std::env::var(CHILD_TICKET).is_ok() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("big.bin");
    let dest = tmp.path().join("dest");
    std::fs::create_dir_all(&dest).unwrap();
    let data = pattern(SIZE);
    std::fs::write(&src, &data).unwrap();

    let sender = Sender::new(Endpoint::bind(presets::N0).await.unwrap(), &tmp.path().join("store")).await.unwrap();
    let share = sender.share(&[src], false, &[]).await.unwrap();

    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["child_receiver", "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD_TICKET, share.ticket.to_string())
        .env(CHILD_DEST, &dest)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = BufReader::new(child.stdout.take().unwrap());
    let line = stdout
        .lines()
        .map_while(Result::ok)
        .find_map(|l| l.split_once(HALF).map(|(_, n)| n.trim().to_owned()))
        .expect("child never reported half way");
    let had_at_kill: u64 = line.parse().unwrap();
    // FsStore commits its index every 500 ms; a crash loses at most that window (T05 finding).
    // Wait past one commit so the test measures resume, not the window.
    std::thread::sleep(std::time::Duration::from_secs(1));
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(dest.join(PARTIAL_DIR).exists(), "partial state survives the kill");
    assert!(!dest.join("big.bin").exists());
    let receiver = Receiver::new(Endpoint::bind(presets::N0).await.unwrap());
    let offer = receiver.fetch_offer(share.ticket.clone()).await.unwrap();
    let received = receiver.accept(&offer, &dest, |_| {}).await.unwrap();
    eprintln!("killed at {had_at_kill} B; resume: {received:?}");

    assert_eq!(std::fs::read(dest.join("big.bin")).unwrap(), data, "bytes identical after resume");
    // Progress counts bytes read off the wire, which can run up to two 16 KiB chunk groups ahead of what's verified on disk.
    assert!(received.resumed + (32 << 10) >= had_at_kill, "everything verified before the kill was kept");
    // `resumed` also counts the tiny file-list blobs; the slack allows that plus one 16 KiB chunk group.
    let fetched_twice = (received.resumed + received.downloaded).saturating_sub(SIZE as u64);
    assert!(fetched_twice <= 32 << 10, "re-downloaded {fetched_twice} B that were already verified");

    drop(share);
    sender.shutdown().await.unwrap();
}

