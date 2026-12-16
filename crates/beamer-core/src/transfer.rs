//! Send and receive files and folders over iroh-blobs (spec R1–R3, R10–R13, ADR-0003).
//!
//! The sender serves a `Collection`: one entry per file (referenced in place, never copied) plus a
//! last entry holding the `Manifest` (folders, skipped items). The receiver reads the offer (names,
//! verified sizes, manifest) without downloading file data, then downloads into
//! `<dest>/.beamer-partial/` and moves each file into place.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use iroh::{
    Endpoint, EndpointId, TransportAddr,
    endpoint::Connection,
    protocol::{AcceptError, ProtocolHandler, Router},
};
use iroh_blobs::{
    BlobFormat, BlobsProtocol, Hash, HashAndFormat,
    api::{
        TempTag,
        blobs::{AddPathOptions, ExportMode, ExportOptions, ImportMode},
        remote::GetProgressItem,
    },
    format::collection::Collection,
    get::request::get_hash_seq_and_sizes,
    protocol::{ChunkRanges, ChunkRangesSeq, GetRequest},
    provider::events::{AbortReason, ConnectMode, EventMask, EventSender, ProviderMessage, RequestMode},
    store::{fs::FsStore, mem::MemStore},
};
use n0_future::StreamExt;
use tokio::sync::watch;

use crate::manifest::{MANIFEST_NAME, MAX_TEXT_BYTES, Manifest, Skipped, gather, validate};
use crate::net::Mode;
use crate::safe_path::safe_join;

/// Receiver-side scratch dir, on the destination's filesystem so finishing is a rename.
pub const PARTIAL_DIR: &str = ".beamer-partial";
/// Caps what an untrusted sender can make us buffer before any file data: about 1M files.
const MAX_LIST_BYTES: u64 = 32 << 20;

pub use iroh_blobs::ticket::BlobTicket;

/// Accepts a bare ticket or a `beam://` link (R8).
pub fn parse_ticket(text: &str) -> Result<BlobTicket> {
    let text = text.trim();
    let text = text.strip_prefix("beam://").unwrap_or(text);
    text.parse().context("that is not a Beamer ticket")
}

/// R17: a short code of the sender's endpoint id, `ABCD-EFGH-IJKL-MNOP` (80 bits of BLAKE3, base32),
/// for two people to compare out of band. Hashed so it can't be confused with a prefix of the id.
pub fn fingerprint(sender: EndpointId) -> String {
    let code = data_encoding::BASE32_NOPAD.encode(&Hash::new(sender.as_bytes()).as_bytes()[..10]);
    code.as_bytes().chunks(4).map(|g| std::str::from_utf8(g).expect("base32 is ASCII")).collect::<Vec<_>>().join("-")
}

/// Receivers send the share's root hash here once every file is in place (R9).
pub const DONE_ALPN: &[u8] = b"beamer/done/1";

/// Shares being served, by root hash. A request for anything else is refused.
type Shares = Arc<Mutex<HashMap<Hash, OpenShare>>>;

#[derive(Debug)]
struct OpenShare {
    keep_sharing: bool,
    /// Receivers that reported done.
    done: watch::Sender<u64>,
    /// Open connections that asked for this share; true while any is open.
    connected: watch::Sender<bool>,
    conns: HashSet<u64>,
}

impl OpenShare {
    fn serving(&self) -> bool {
        self.keep_sharing || *self.done.borrow() == 0
    }
}

pub struct Sender {
    store: FsStore,
    router: Router,
    shares: Shares,
}

/// A live share. Dropping it stops serving it.
pub struct Share {
    pub ticket: BlobTicket,
    /// Items left out (symlinks, names Windows can't store, unreadable); also shown to the receiver.
    pub skipped: Vec<Skipped>,
    done: watch::Receiver<u64>,
    connected: watch::Receiver<bool>,
    shares: Shares,
    _root: TempTag,
}

impl Share {
    /// Counts receivers that finished. A one-time share stops serving new requests at 1.
    pub fn receivers_done(&self) -> watch::Receiver<u64> {
        self.done.clone()
    }

    /// True while a receiver is connected: reading the offer or downloading. Clears when it leaves
    /// (closed connection, or the idle timeout if it vanished).
    pub fn receiver_connected(&self) -> watch::Receiver<bool> {
        self.connected.clone()
    }

    /// Switches keep-sharing while sharing. Turning it on reopens a one-time share that already finished.
    pub fn set_keep_sharing(&self, on: bool) {
        if let Some(share) = self.shares.lock().unwrap().get_mut(&self.ticket.hash()) {
            share.keep_sharing = on;
        }
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        self.shares.lock().unwrap().remove(&self.ticket.hash());
    }
}

impl Sender {
    /// `store_dir` holds the sender's index (outboards only, files are referenced in place).
    pub async fn new(endpoint: Endpoint, store_dir: &Path) -> Result<Self> {
        let store = FsStore::load(store_dir).await?;
        let shares = Shares::default();
        // Every get request is checked: only open shares' roots, never a bare blob from the store.
        let mask = EventMask {
            connected: ConnectMode::Notify,
            get: RequestMode::Intercept,
            get_many: RequestMode::Disabled,
            ..EventMask::DEFAULT
        };
        let (events, mut requests) = EventSender::channel(32, mask);
        let gate = shares.clone();
        tokio::spawn(async move {
            while let Some(msg) = requests.recv().await {
                match msg {
                    ProviderMessage::GetRequestReceived(msg) => {
                        let open = gate
                            .lock()
                            .unwrap()
                            .get_mut(&msg.inner.request.hash)
                            .filter(|s| s.serving())
                            .map(|s| {
                                s.conns.insert(msg.inner.connection_id);
                                s.connected.send_if_modified(|c| !std::mem::replace(c, true));
                            })
                            .is_some();
                        msg.tx.send(if open { Ok(()) } else { Err(AbortReason::Permission) }).await.ok();
                    }
                    ProviderMessage::ConnectionClosed(msg) => {
                        for s in gate.lock().unwrap().values_mut() {
                            if s.conns.remove(&msg.inner.connection_id) && s.conns.is_empty() {
                                s.connected.send_replace(false);
                            }
                        }
                    }
                    _ => {}
                }
            }
        });
        let router = Router::builder(endpoint)
            .accept(iroh_blobs::ALPN, BlobsProtocol::new(&store, Some(events)))
            .accept(DONE_ALPN, DoneProtocol(shares.clone()))
            .spawn();
        Ok(Self { store, router, shares })
    }

    /// Shares files and folders. Each chosen item keeps its own name at the top of the receiver's destination.
    /// One-time unless `keep_sharing`: after the first receiver finishes, new requests are refused.
    /// `exclude`: see `gather`.
    pub async fn share(&self, paths: &[PathBuf], keep_sharing: bool, exclude: &[String]) -> Result<Share> {
        let gathered = gather(paths, exclude)?;
        self.publish(gathered.files, gathered.manifest, keep_sharing).await
    }

    /// Shares a text message: the receiver reads it with the offer, nothing is written to its disk.
    pub async fn share_text(&self, text: String, keep_sharing: bool) -> Result<Share> {
        ensure!(!text.trim().is_empty(), "nothing to share: the text is empty");
        ensure!(text.len() <= MAX_TEXT_BYTES, "text is over {} KB: send it as a file instead", MAX_TEXT_BYTES >> 10);
        self.publish(Vec::new(), Manifest { text: Some(text), ..Manifest::default() }, keep_sharing).await
    }

    async fn publish(&self, files: Vec<(String, PathBuf)>, manifest: Manifest, keep_sharing: bool) -> Result<Share> {
        let mut collection = Collection::default();
        for (name, path) in files {
            let tag = self
                .store
                .blobs()
                .add_path_with_opts(AddPathOptions { path, format: BlobFormat::Raw, mode: ImportMode::TryReference })
                .await?;
            collection.push(name, tag.hash);
        }
        let manifest_tag = self.store.add_bytes(serde_json::to_vec(&manifest)?).await?;
        collection.push(MANIFEST_NAME.to_owned(), manifest_tag.hash);
        let root = collection.store(&self.store).await?;
        let ticket = BlobTicket::new(self.router.endpoint().addr(), root.hash(), BlobFormat::HashSeq);
        let (done_tx, done) = watch::channel(0);
        let (connected_tx, connected) = watch::channel(false);
        self.shares
            .lock()
            .unwrap()
            .insert(root.hash(), OpenShare { keep_sharing, done: done_tx, connected: connected_tx, conns: HashSet::new() });
        Ok(Share { ticket, skipped: manifest.skipped, done, connected, shares: self.shares.clone(), _root: root })
    }

    /// The id every ticket of this sender carries; see `fingerprint`.
    pub fn endpoint_id(&self) -> EndpointId {
        self.router.endpoint().id()
    }

    /// Also shuts down the store: `BlobsProtocol` does that when the router stops.
    pub async fn shutdown(self) -> Result<()> {
        Ok(self.router.shutdown().await?)
    }
}

/// Anyone holding the ticket can report done; they could also just download it, so no extra check.
#[derive(Debug, Clone)]
struct DoneProtocol(Shares);

impl ProtocolHandler for DoneProtocol {
    async fn accept(&self, conn: Connection) -> Result<(), AcceptError> {
        let mut recv = conn.accept_uni().await?;
        let bytes = recv.read_to_end(32).await.map_err(AcceptError::from_err)?;
        if let Ok(hash) = <[u8; 32]>::try_from(bytes.as_slice())
            && let Some(share) = self.0.lock().unwrap().get(&Hash::from_bytes(hash))
        {
            share.done.send_modify(|n| *n += 1);
        }
        conn.close(0u32.into(), b"");
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferFile {
    pub name: String,
    pub size: u64,
}

/// What the sender offers, read before anything is downloaded. Sizes are verified (BLAKE3 last chunk);
/// every name has passed `validate`.
#[derive(Debug, Clone)]
pub struct Offer {
    pub ticket: BlobTicket,
    pub files: Vec<OfferFile>,
    /// Every folder, including empty ones.
    pub dirs: Vec<String>,
    /// What the sender left out and why.
    pub skipped: Vec<Skipped>,
    /// A text share: the message itself, already here; `files` and `dirs` are empty. See `take_text`.
    pub text: Option<String>,
    /// Held open while the offer lives, so the sender sees this receiver until it accepts or drops the offer.
    _conn: Connection,
}

impl Offer {
    /// The sender's privacy mode, read from the ticket's addresses.
    pub fn mode(&self) -> Mode {
        Mode::of(self.ticket.addr())
    }

    pub fn total_size(&self) -> u64 {
        // Sizes come from the sender: saturate so a hostile offer can't wrap past the free-space check.
        self.files.iter().fold(0u64, |sum, f| sum.saturating_add(f.size))
    }

    /// Disk needed in the destination: the files, their hash trees (~1/256) and some headroom.
    pub fn space_needed(&self) -> u64 {
        let total = self.total_size();
        total.saturating_add(total / 128).saturating_add(16 << 20)
    }
}

/// Free bytes on the filesystem holding `dest`, for the Accept preflight (R11).
pub fn available_space(dest: &Path) -> Result<u64> {
    fs4::available_space(dest).with_context(|| format!("can't read free space on {}", dest.display()))
}

/// Download progress. `bytes` counts verified data already on disk from earlier sessions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub bytes: u64,
    pub total: u64,
}

/// What one `accept` call moved over the network.
#[derive(Debug, Clone, Copy)]
pub struct Received {
    /// Verified bytes that were already in `.beamer-partial/` (a resume).
    pub resumed: u64,
    /// Payload bytes fetched in this session.
    pub downloaded: u64,
}

/// The path data takes right now (R7): direct IP or relay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathInfo {
    pub direct: bool,
    /// Through Tor (Anonymous mode); neither direct nor relay.
    pub tor: bool,
    pub ipv6: bool,
    /// `ip:port` or the relay URL.
    pub remote: String,
    pub rtt: Duration,
}

/// What `accept` reports while it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Progress(Progress),
    /// Sent when the path changes and every 500 ms, for the badge's RTT.
    Path(PathInfo),
    /// Direct-only: the path fell back to relay, so the request was cancelled until a direct path returns.
    Paused,
}

/// ADR-0002: how long direct-only waits for hole punching before giving up.
pub const DIRECT_TIMEOUT: Duration = Duration::from_secs(30);

fn selected_path(conn: &Connection) -> Option<PathInfo> {
    conn.paths().iter().find(|p| p.is_selected()).map(|p| PathInfo {
        direct: p.is_ip(),
        tor: matches!(p.remote_addr(), TransportAddr::Custom(_)),
        ipv6: matches!(p.remote_addr(), TransportAddr::Ip(a) if a.is_ipv6()),
        remote: p.remote_addr().to_string(),
        rtt: p.rtt(),
    })
}

fn on_relay(conn: &Connection) -> bool {
    conn.paths().iter().any(|p| p.is_selected() && !p.is_ip())
}

/// Returns once the selected path is direct; errors after `DIRECT_TIMEOUT`.
async fn wait_direct(conn: &Connection) -> Result<()> {
    let mut paths = conn.paths_stream();
    let direct = async {
        while let Some(list) = paths.next().await {
            if list.iter().any(|p| p.is_selected() && p.is_ip()) {
                return true;
            }
        }
        false
    };
    let found = tokio::time::timeout(DIRECT_TIMEOUT, direct).await.unwrap_or(false);
    ensure!(
        found,
        "no direct path to the sender (relay only); direct-only mode won't send data through the relay. \
         Try again later to resume, or turn off direct-only"
    );
    Ok(())
}

/// Cheap to clone: copies share the endpoint, so per-transfer settings don't rebind.
#[derive(Clone)]
pub struct Receiver {
    endpoint: Endpoint,
    direct_only: bool,
}

impl Receiver {
    pub fn new(endpoint: Endpoint) -> Self {
        Self { endpoint, direct_only: false }
    }

    /// R6: no blob request (offer included) goes out until the selected path is a direct IP path.
    pub fn direct_only(mut self, on: bool) -> Self {
        self.direct_only = on;
        self
    }

    async fn connect(&self, ticket: &BlobTicket) -> Result<Connection> {
        // R15: never downgrade. A Private ticket needs an endpoint without IP transports (no direct path
        // can exist), an Anonymous one a Tor endpoint. Callers bind with `Mode::of(ticket.addr())`.
        let (wanted, have) = (Mode::of(ticket.addr()), Mode::of_endpoint(&self.endpoint));
        ensure!(wanted == have, "this is a {wanted} share, but the receiver is set up for {have}");
        ensure!(
            !self.direct_only || wanted == Mode::Fast,
            "this is a {wanted} share: its data never takes a direct path. Turn off direct-only to receive it"
        );
        let conn = self.endpoint.connect(ticket.addr().clone(), iroh_blobs::ALPN).await?;
        if self.direct_only {
            wait_direct(&conn).await?;
        }
        Ok(conn)
    }

    pub async fn fetch_offer(&self, ticket: BlobTicket) -> Result<Offer> {
        ensure!(ticket.format() == BlobFormat::HashSeq, "this ticket is not a Beamer share");
        let conn = self.connect(&ticket).await?;
        // Children: [names, file 1 … file n, manifest]
        let (hash_seq, sizes) = get_hash_seq_and_sizes(&conn, &ticket.hash(), MAX_LIST_BYTES, None).await?;
        let n = sizes.len();
        ensure!(n >= 2 && n == hash_seq.len(), "this ticket is not a Beamer share");
        ensure!(sizes[0] <= MAX_LIST_BYTES && sizes[n - 1] <= MAX_LIST_BYTES, "file list is too large");

        // Fetch the root, the names and the manifest; no file data.
        let mem = MemStore::new();
        let ranges = [ChunkRanges::all(), ChunkRanges::all()]
            .into_iter()
            .chain(std::iter::repeat_n(ChunkRanges::empty(), n - 2))
            .chain([ChunkRanges::all()]);
        let request = GetRequest::new(ticket.hash(), ChunkRangesSeq::from_ranges(ranges));
        mem.remote().execute_get(conn.clone(), request).complete().await?;
        let collection = Collection::load(ticket.hash(), &*mem).await?;
        let (manifest_name, manifest_hash) = collection.iter().last().context("empty share")?;
        ensure!(manifest_name == MANIFEST_NAME, "this ticket is not a Beamer share");
        let manifest: Manifest = serde_json::from_slice(&mem.blobs().get_bytes(*manifest_hash).await?)
            .context("the share's folder list is damaged")?;

        let files: Vec<OfferFile> = collection
            .iter()
            .take(n - 2)
            .zip(&sizes[1..n - 1])
            .map(|((name, _), &size)| OfferFile { name: name.clone(), size })
            .collect();
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        validate(&names, &manifest.dirs)?;
        if let Some(text) = &manifest.text {
            ensure!(files.is_empty() && manifest.dirs.is_empty(), "a text share can't carry files");
            ensure!(text.len() <= MAX_TEXT_BYTES, "the text is too large");
        }
        Ok(Offer { ticket, files, dirs: manifest.dirs, skipped: manifest.skipped, text: manifest.text, _conn: conn })
    }

    /// Downloads into `dest`, refusing unsafe names, existing files and a too-full disk before any data moves.
    /// Calling it again with the same offer and `dest` after a crash resumes from the verified chunks
    /// left in `<dest>/.beamer-partial/`.
    pub async fn accept(&self, offer: &Offer, dest: &Path, mut on_event: impl FnMut(Event)) -> Result<Received> {
        ensure!(offer.text.is_none(), "this share is a text message: read it with take_text, nothing to save");
        let dest = std::path::absolute(dest)?;
        ensure!(dest.is_dir(), "{} is not a folder", dest.display());
        let targets = offer
            .files
            .iter()
            .map(|f| {
                let target = safe_join(&dest, &f.name).with_context(|| format!("unsafe file name {:?}", f.name))?;
                // shortcut: refuse instead of rename/overwrite prompts; the receive UI (T12) asks.
                // A crash between two renames at the very end also lands here on resume.
                ensure!(!target.exists(), "{} already exists", target.display());
                Ok(target)
            })
            .collect::<Result<Vec<_>>>()?;
        let dirs = offer
            .dirs
            .iter()
            .map(|d| safe_join(&dest, d).with_context(|| format!("unsafe folder name {d:?}")))
            .collect::<Result<Vec<_>>>()?;

        let store = FsStore::load(dest.join(PARTIAL_DIR)).await?;
        let result = match self.connect(&offer.ticket).await {
            Ok(conn) => download(&store, conn, self.direct_only, offer, &dest, &targets, &mut on_event).await,
            Err(e) => Err(e),
        };
        store.shutdown().await?;
        let received = result?;
        for dir in dirs {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::remove_dir_all(dest.join(PARTIAL_DIR))?;
        // shortcut: best effort; if this is lost a one-time share stays open until the sender closes it.
        tokio::time::timeout(Duration::from_secs(5), self.say_done(&offer.ticket)).await.ok();
        Ok(received)
    }

    /// A text share's message; also tells the sender it was received, closing a one-time share.
    pub async fn take_text(&self, offer: &Offer) -> Result<String> {
        let text = offer.text.clone().context("this share has files, not a text message")?;
        // shortcut: best effort, as in `accept`.
        tokio::time::timeout(Duration::from_secs(5), self.say_done(&offer.ticket)).await.ok();
        Ok(text)
    }

    async fn say_done(&self, ticket: &BlobTicket) -> Result<()> {
        let conn = self.endpoint.connect(ticket.addr().clone(), DONE_ALPN).await?;
        let mut send = conn.open_uni().await?;
        send.write_all(ticket.hash().as_bytes()).await?;
        send.finish()?;
        // The sender closes once it has counted us, so the share is closed when accept returns.
        conn.closed().await;
        Ok(())
    }
}

async fn download(
    store: &FsStore,
    conn: Connection,
    direct_only: bool,
    offer: &Offer,
    dest: &Path,
    targets: &[PathBuf],
    on_event: &mut impl FnMut(Event),
) -> Result<Received> {
    let total = offer.total_size();
    let content = HashAndFormat::hash_seq(offer.ticket.hash());
    // Includes the small list blobs, hence the clamp.
    let resumed = store.remote().local(content).await?.local_bytes().min(total);
    // Bytes already in .beamer-partial/ are already taken from the free space.
    let needed = offer.space_needed().saturating_sub(resumed);
    let available = available_space(dest)?;
    ensure!(
        available >= needed,
        "not enough free space in {}: needs {needed} bytes, {available} available",
        dest.display()
    );

    on_event(Event::Progress(Progress { bytes: resumed, total }));
    if let Some(path) = selected_path(&conn) {
        on_event(Event::Path(path));
    }
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    let mut downloaded = 0;
    // One pass per request; direct-only cancels the request on relay and starts a new one from what's on disk.
    'request: loop {
        let base = store.remote().local(content).await?.local_bytes().min(total);
        let mut sent = 0;
        let mut paths = conn.paths_stream();
        let stream = store.remote().fetch(conn.clone(), content).stream();
        let mut stream = std::pin::pin!(stream);
        'stream: loop {
            tokio::select! {
                item = stream.next() => match item {
                    Some(GetProgressItem::Progress(bytes)) => {
                        sent = bytes;
                        on_event(Event::Progress(Progress { bytes: (base + bytes).min(total), total }));
                    }
                    Some(GetProgressItem::Done(stats)) => {
                        downloaded += stats.payload_bytes_read;
                        break 'request;
                    }
                    Some(GetProgressItem::Error(e)) => return Err(e.into()),
                    None => anyhow::bail!("download ended without finishing"),
                },
                Some(_) = paths.next() => {
                    if let Some(path) = selected_path(&conn) {
                        on_event(Event::Path(path));
                    }
                    if direct_only && on_relay(&conn) {
                        downloaded += sent;
                        on_event(Event::Paused);
                        break 'stream;
                    }
                }
                _ = tick.tick() => {
                    if let Some(path) = selected_path(&conn) {
                        on_event(Event::Path(path));
                    }
                }
            }
        }
        // Dropping the stream above cancelled the request; nothing more crosses the relay.
        drop(paths);
        wait_direct(&conn).await?;
    }

    // Same root hash as the offer, so the same names in the same order; the manifest is last.
    let collection = Collection::load(offer.ticket.hash(), &**store).await?;
    ensure!(collection.len() == targets.len() + 1, "file list does not match the offer");
    for ((_, hash), target) in collection.iter().zip(targets) {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        store
            .blobs()
            .export_with_opts(ExportOptions { hash: *hash, mode: ExportMode::TryReference, target: target.clone() })
            .await?;
    }
    Ok(Received { resumed, downloaded })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_is_stable_short_and_per_id() {
        let a = iroh::SecretKey::from_bytes(&[1; 32]).public();
        let b = iroh::SecretKey::from_bytes(&[2; 32]).public();
        assert_eq!(fingerprint(a), fingerprint(a));
        assert_ne!(fingerprint(a), fingerprint(b));
        let code = fingerprint(a);
        assert_eq!(code.len(), 19, "{code}");
        assert!(code.split('-').all(|g| g.len() == 4 && g.chars().all(|c| c.is_ascii_uppercase() || ('2'..='7').contains(&c))), "{code}");
    }
}
