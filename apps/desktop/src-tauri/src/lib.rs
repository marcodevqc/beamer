//! Tauri commands over beamer-core. One share and one receive at a time (T11, T12).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use beamer_core::manifest::Skipped;
use beamer_core::net::{self, Mode, Net};
use beamer_core::transfer::{self, Event, Offer, OnClash, Receiver, Sender, Share, TorRelay, fingerprint};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, ipc::Channel};
use tauri_plugin_opener::OpenerExt;
use tokio::sync::Mutex;
use tokio::task::AbortHandle;

#[derive(Default)]
struct Engine {
    /// Bound on the first share; kept until a share asks for other network settings (mode, relay).
    sender: Option<(Net, Sender)>,
    share: Option<Share>,
    /// Bound on the first offer, per the ticket's mode; separate endpoint from the sender's.
    receiver: Option<(Net, Receiver)>,
    /// The last fetched offer and the receiver (with its direct-only setting) that read it.
    offer: Option<(Receiver, Offer)>,
    receiving: Option<AbortHandle>,
    /// Where the last finished download went: the only folder `open_received` opens.
    received: Option<PathBuf>,
    /// Bumped by `leave_receive`: an offer that arrives after the page left is dropped, not kept.
    receive_gen: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OfferView {
    mode: Mode,
    fingerprint: String,
    files: Vec<FileView>,
    empty_dirs: usize,
    skipped: Vec<Skipped>,
    /// A text share's message (untrusted: rendered as text, never as HTML).
    text: Option<String>,
    total: u64,
    space_needed: u64,
}

#[derive(Serialize)]
struct FileView {
    name: String,
    size: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", tag = "event", content = "data")]
enum TransferEvent {
    Progress { bytes: u64, total: u64 },
    Path { direct: bool, tor: bool, ipv6: bool, remote: String, rtt_ms: u64, circuit: Vec<RelayView> },
    Paused,
}

/// One Tor relay on our half of the circuit.
#[derive(Clone, Serialize)]
struct RelayView {
    nickname: String,
    fingerprint: String,
    country: String,
}

impl From<TorRelay> for RelayView {
    fn from(r: TorRelay) -> Self {
        RelayView { nickname: r.nickname, fingerprint: r.fingerprint, country: r.country }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReceivedView {
    resumed: u64,
    downloaded: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ShareInfo {
    ticket: String,
    skipped: Vec<Skipped>,
    mode: Mode,
    fingerprint: String,
}

/// Sent on every change: whether a receiver is connected now, and receivers that finished.
#[derive(Clone, Serialize)]
struct Activity {
    connected: bool,
    done: u64,
    /// Anonymous only: our half of the Tor circuit to the latest receiver.
    circuit: Vec<RelayView>,
}

fn err(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

/// Network settings from the page (Settings screen).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NetSettings {
    relay: Option<String>,
}

impl NetSettings {
    /// The relay URL is checked here too; the page's check is only a hint.
    fn net(self, mode: Mode, app: &AppHandle) -> Result<Net, String> {
        let relay = self.relay.filter(|r| !r.trim().is_empty()).map(|r| net::parse_relay(&r)).transpose().map_err(err)?;
        let tor_dir = Some(app.path().app_local_data_dir().map_err(err)?.join("tor"));
        Ok(Net { mode, relay, tor_dir, announce: false })
    }
}

/// What a share carries: files and folders, or a text message.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum What {
    Files {
        paths: Vec<PathBuf>,
        exclude: Vec<String>,
        /// T27: send photos without their metadata.
        #[serde(default, rename = "stripMetadata")]
        strip_metadata: bool,
    },
    Text { text: String },
}

/// Sender index (hash trees, ~1/256 of the data); per process so two app windows never share it.
fn store_dir(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_cache_dir().map_err(err)?.join(format!("send-{}", std::process::id())))
}

#[tauri::command]
async fn start_share(
    app: AppHandle,
    engine: State<'_, Mutex<Engine>>,
    what: What,
    keep_sharing: bool,
    mode: Mode,
    settings: NetSettings,
    on_activity: Channel<Activity>,
) -> Result<ShareInfo, String> {
    let net = settings.net(mode, &app)?;
    // shortcut: hashing holds the lock, so Stop waits until it ends; add cancellation if 500 GB prep feels stuck.
    let mut engine = engine.lock().await;
    engine.share = None;
    if engine.sender.as_ref().is_some_and(|(had, _)| *had != net)
        && let Some((_, old)) = engine.sender.take()
    {
        old.shutdown().await.ok();
    }
    if engine.sender.is_none() {
        // shortcut: the sender endpoint (and its LAN announcement) outlives a share until the app closes or the
        // network settings change; rebind per share if that matters.
        let endpoint = net::bind(&Net { announce: true, ..net.clone() }).await.map_err(err)?;
        engine.sender = Some((net, Sender::new(endpoint, &store_dir(&app)?).await.map_err(err)?));
    }
    let sender = &engine.sender.as_ref().expect("bound above").1;
    let share = match what {
        What::Files { paths, exclude, strip_metadata } => {
            sender.set_strip_metadata(strip_metadata);
            sender.share(&paths, keep_sharing, &exclude).await
        }
        What::Text { text } => sender.share_text(text, keep_sharing).await,
    }
    .map_err(err)?;
    let info = ShareInfo {
        ticket: share.ticket.to_string(),
        skipped: share.skipped.clone(),
        mode: Mode::of(share.ticket.addr()),
        fingerprint: fingerprint(sender.endpoint_id()),
    };

    // Ends when the share is dropped (its watch senders go with it) or the page stops listening.
    let (mut done, mut connected, circuit) = (share.receivers_done(), share.receiver_connected(), share.receiver_circuit());
    tauri::async_runtime::spawn(async move {
        loop {
            let circuit = circuit().into_iter().map(RelayView::from).collect();
            let now = Activity { connected: *connected.borrow_and_update(), done: *done.borrow_and_update(), circuit };
            if on_activity.send(now).is_err() {
                return;
            }
            let changed = tokio::select! {
                r = done.changed() => r,
                r = connected.changed() => r,
            };
            if changed.is_err() {
                return;
            }
        }
    });
    engine.share = Some(share);
    Ok(info)
}

#[tauri::command]
async fn set_keep_sharing(engine: State<'_, Mutex<Engine>>, on: bool) -> Result<(), String> {
    if let Some(share) = &engine.lock().await.share {
        share.set_keep_sharing(on);
    }
    Ok(())
}

/// T24: no new receivers after `secs` from now; `None` clears it.
#[tauri::command]
async fn set_expiry(engine: State<'_, Mutex<Engine>>, secs: Option<u64>) -> Result<(), String> {
    if let Some(share) = &engine.lock().await.share {
        share.set_expiry(secs.map(std::time::Duration::from_secs));
    }
    Ok(())
}

#[tauri::command]
async fn stop_share(engine: State<'_, Mutex<Engine>>) -> Result<(), String> {
    engine.lock().await.share = None;
    Ok(())
}

/// Connects and reads the offer (names, verified sizes); no file data is fetched (R10).
#[tauri::command]
async fn fetch_offer(
    app: AppHandle,
    engine: State<'_, Mutex<Engine>>,
    ticket: String,
    direct_only: bool,
    settings: NetSettings,
) -> Result<OfferView, String> {
    let ticket = transfer::parse_ticket(&ticket).map_err(err)?;
    // The receiver goes the way the sender chose: a Private or Anonymous ticket is never fetched directly.
    let net = settings.net(Mode::of(ticket.addr()), &app)?;
    let (receiver, started_gen) = {
        let mut engine = engine.lock().await;
        if engine.receiver.as_ref().is_none_or(|(had, _)| *had != net) {
            engine.receiver = Some((net.clone(), Receiver::new(net::bind(&net).await.map_err(err)?)));
        }
        (engine.receiver.as_ref().expect("bound above").1.clone().direct_only(direct_only), engine.receive_gen)
    };
    let offer = receiver.fetch_offer(ticket).await.map_err(|e| {
        format!("Couldn’t get the offer. The sender may have stopped sharing, or this one-time ticket was already used. ({e:#})")
    })?;
    let view = OfferView {
        mode: offer.mode(),
        fingerprint: fingerprint(offer.ticket.addr().id),
        files: offer.files.iter().map(|f| FileView { name: f.name.clone(), size: f.size }).collect(),
        empty_dirs: empty_dirs(&offer.dirs, offer.files.iter().map(|f| f.name.as_str())),
        skipped: offer.skipped.clone(),
        text: offer.text.clone(),
        total: offer.total_size(),
        space_needed: offer.space_needed(),
    };
    let mut engine = engine.lock().await;
    if engine.receive_gen != started_gen {
        // Dropping the offer closes its connection, so the sender doesn't keep showing us as connected.
        return Err("Cancelled.".into());
    }
    engine.offer = Some((receiver, offer));
    Ok(view)
}

/// Folders with no file anywhere below them. One pass: an offer can list a million files.
fn empty_dirs<'a>(dirs: &[String], files: impl Iterator<Item = &'a str>) -> usize {
    let full: HashSet<&str> = files.flat_map(|f| f.match_indices('/').map(|(i, _)| &f[..i])).collect();
    dirs.iter().filter(|d| !full.contains(d.as_str())).count()
}

/// Android: turns picked content:// URIs into files the core can read (elsewhere the paths pass through).
#[tauri::command]
async fn local_paths(app: AppHandle, paths: Vec<PathBuf>) -> Result<Vec<PathBuf>, String> {
    #[cfg(target_os = "android")]
    return android::local_copies(&app, paths).await;
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        Ok(paths)
    }
}

/// Where received files go unless the user picks a folder.
#[tauri::command]
fn default_destination(app: AppHandle) -> Result<PathBuf, String> {
    #[cfg(target_os = "android")]
    if let Some(dir) = android::public_downloads() {
        return Ok(dir);
    }
    app.path().download_dir().map_err(err)
}

#[tauri::command]
fn free_space(dest: PathBuf) -> Result<u64, String> {
    transfer::available_space(&dest).map_err(err)
}

/// How many offered files are already in `dest`, so the Offer screen can ask replace or keep both.
#[tauri::command]
async fn existing_files(engine: State<'_, Mutex<Engine>>, dest: PathBuf) -> Result<usize, String> {
    let engine = engine.lock().await;
    let (_, offer) = engine.offer.as_ref().ok_or("No offer; open the ticket again.")?;
    Ok(offer.existing(&dest))
}

/// Downloads the last fetched offer into `dest`; re-running with the same ticket and folder resumes.
#[tauri::command]
async fn accept_offer(engine: State<'_, Mutex<Engine>>, dest: PathBuf, on_clash: OnClash, on_event: Channel<TransferEvent>) -> Result<ReceivedView, String> {
    let Some((receiver, offer)) = engine.lock().await.offer.clone() else {
        return Err("No offer to accept; open the ticket again.".into());
    };
    let folder = dest.clone();
    let task = tokio::spawn(async move {
        let mut sent = None::<Instant>;
        receiver
            .on_clash(on_clash)
            .accept(&offer, &dest, |event| {
                let out = match event {
                    // At most 10 progress events a second over IPC, always the last one.
                    Event::Progress(p) => {
                        if p.bytes < p.total && sent.is_some_and(|t| t.elapsed() < Duration::from_millis(100)) {
                            return;
                        }
                        sent = Some(Instant::now());
                        TransferEvent::Progress { bytes: p.bytes, total: p.total }
                    }
                    Event::Path(p) => TransferEvent::Path {
                        direct: p.direct,
                        tor: p.tor,
                        ipv6: p.ipv6,
                        remote: p.remote,
                        rtt_ms: p.rtt.as_millis() as u64,
                        circuit: p.circuit.into_iter().map(RelayView::from).collect(),
                    },
                    Event::Paused => TransferEvent::Paused,
                };
                on_event.send(out).ok();
            })
            .await
    });
    engine.lock().await.receiving = Some(task.abort_handle());
    let result = task.await;
    {
        let mut engine = engine.lock().await;
        engine.receiving = None;
        if matches!(result, Ok(Ok(_))) {
            engine.received = Some(folder);
        }
    }
    match result {
        Ok(r) => r.map(|r| ReceivedView { resumed: r.resumed, downloaded: r.downloaded }).map_err(err),
        Err(e) if e.is_cancelled() => Err("Stopped. Open the same ticket and folder again to resume.".into()),
        Err(e) => Err(err(e)),
    }
}

/// Shows the last finished download's folder in the file manager. Takes no path: the page can't open others.
#[tauri::command]
async fn open_received(app: AppHandle, engine: State<'_, Mutex<Engine>>) -> Result<(), String> {
    let dir = engine.lock().await.received.clone().ok_or("Nothing received yet.")?;
    if !dir.is_dir() {
        return Err("That folder is gone.".into());
    }
    app.opener().open_path(dir.to_string_lossy(), None::<&str>).map_err(err)
}

/// A text offer's message is already on screen; this tells the sender it arrived (closing a one-time share).
#[tauri::command]
async fn take_text(engine: State<'_, Mutex<Engine>>) -> Result<(), String> {
    let Some((receiver, offer)) = engine.lock().await.offer.clone() else {
        return Err("No offer; open the ticket again.".into());
    };
    receiver.take_text(&offer).await.map(drop).map_err(err)
}

/// Stops the running download; the offer stays for Resume. Verified data stays in `<dest>/.beamer-partial`.
#[tauri::command]
async fn cancel_receive(engine: State<'_, Mutex<Engine>>) -> Result<(), String> {
    if let Some(task) = engine.lock().await.receiving.take() {
        task.abort();
    }
    Ok(())
}

/// Leaving the receive screens: stops any download and drops the offer, closing its connection so the
/// sender sees us leave.
#[tauri::command]
async fn leave_receive(engine: State<'_, Mutex<Engine>>) -> Result<(), String> {
    let mut engine = engine.lock().await;
    if let Some(task) = engine.receiving.take() {
        task.abort();
    }
    engine.offer = None;
    engine.receive_gen += 1;
    Ok(())
}

/// T29: paths the app was asked to send (command line, a second launch, macOS "Open with"), waiting for the
/// Send panel to take them.
#[derive(Default)]
struct Launch(std::sync::Mutex<Vec<PathBuf>>);

/// The paths in a command line: existing files and folders, relative ones against `cwd`. The program name
/// and anything that looks like a flag are skipped.
fn launch_paths(args: impl IntoIterator<Item = String>, cwd: &Path) -> Vec<PathBuf> {
    args.into_iter().skip(1).filter(|a| !a.starts_with('-')).map(|a| cwd.join(a)).filter(|p| p.exists()).collect()
}

fn queue_paths(app: &AppHandle, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    app.state::<Launch>().0.lock().unwrap_or_else(|e| e.into_inner()).extend(paths);
    app.emit("open-paths", ()).ok();
}

/// Hands the waiting paths to the Send panel, once.
#[tauri::command]
fn take_launch_paths(launch: State<'_, Launch>) -> Vec<PathBuf> {
    std::mem::take(&mut *launch.0.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Closing normally takes about 0.1 s. If the window system, the webview or a stalled disk blocks it, end the
/// process anyway instead of leaving a frozen window. Verified data of a running download is already on disk.
#[cfg(desktop)]
fn exit_even_if_stuck(app: AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        // On its own thread: the disk may be what is stuck.
        std::thread::spawn(move || store_dir(&app).map(std::fs::remove_dir_all));
        std::thread::sleep(Duration::from_millis(500));
        // `_exit`, not `exit`: exit handlers (GPU driver, GTK) can be what hangs.
        #[cfg(unix)]
        unsafe {
            libc::_exit(0)
        }
        #[cfg(not(unix))]
        std::process::exit(0)
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let cwd = std::env::current_dir().unwrap_or_default();
    #[cfg_attr(mobile, allow(unused_mut))]
    let mut builder = tauri::Builder::default();
    // Desktop only: phones have no second launches, and Android updates come from the APK.
    // `pnpm second` (BEAMER_SECOND=1) runs a second window on purpose, to send between two on one machine.
    #[cfg(desktop)]
    if std::env::var_os("BEAMER_SECOND").is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            if let Some(window) = app.get_webview_window("main") {
                window.unminimize().ok();
                window.set_focus().ok();
            }
            queue_paths(app, launch_paths(args, Path::new(&cwd)));
        }));
    }
    #[cfg(desktop)]
    {
        builder = builder.plugin(tauri_plugin_updater::Builder::new().build()).plugin(tauri_plugin_process::init());
    }
    #[cfg(target_os = "android")]
    {
        builder = builder.plugin(tauri_plugin_fs::init());
    }
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(Mutex::new(Engine::default()))
        .manage(Launch(std::sync::Mutex::new(launch_paths(std::env::args(), &cwd))))
        .invoke_handler(tauri::generate_handler![start_share, set_keep_sharing, set_expiry, stop_share, fetch_offer, free_space, existing_files, accept_offer, take_text, open_received, cancel_receive, leave_receive, take_launch_paths, default_destination, local_paths])
        .build(tauri::generate_context!())
        .expect("error while building Beamer")
        .run(|app, event| {
            // macOS hands "Open with" files to the running app as events, not arguments.
            #[cfg(target_os = "macos")]
            if let RunEvent::Opened { urls } = &event {
                queue_paths(app, urls.iter().filter_map(|u| u.to_file_path().ok()).collect());
            }
            #[cfg(desktop)]
            if let RunEvent::WindowEvent { event: tauri::WindowEvent::CloseRequested { .. }, .. } = &event {
                exit_even_if_stuck(app.clone());
            }
            if let RunEvent::Exit = event
                && let Ok(dir) = store_dir(app)
            {
                // shortcut: a crash leaves this dir behind; prune stale send-* dirs at startup if it piles up.
                std::fs::remove_dir_all(dir).ok();
            }
        });
}

/// Android: the picker hands out content:// URIs and phones have one shared Download folder.
#[cfg(target_os = "android")]
mod android {
    use std::path::{Path, PathBuf};
    use tauri::AppHandle;
    use tauri_plugin_fs::{FilePath, FsExt, OpenOptions};

    /// `Download/Beamer` on the phone's shared storage, where the Files app shows it.
    // shortcut: the primary user's storage only; a work profile (/storage/emulated/10) falls back to app storage.
    pub fn public_downloads() -> Option<PathBuf> {
        let dir = PathBuf::from("/storage/emulated/0/Download/Beamer");
        std::fs::create_dir_all(&dir).ok().map(|()| dir)
    }

    /// Copies each picked content:// file into the app cache under its own name, so the core reads a path.
    // shortcut: copies (the phone needs room for a second copy) instead of reading in place; the copies go
    // when the app's cache is cleared or the app exits.
    pub async fn local_copies(app: &AppHandle, picked: Vec<PathBuf>) -> Result<Vec<PathBuf>, String> {
        let dir = super::store_dir(app)?.join(format!("picked-{}", std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_nanos()));
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            for (i, p) in picked.into_iter().enumerate() {
                let Some(uri) = p.to_str().filter(|s| s.starts_with("content://")) else {
                    out.push(p);
                    continue;
                };
                let url: tauri::Url = uri.parse().map_err(|e| format!("{uri}: {e}"))?;
                let mut src = app
                    .fs()
                    .open(FilePath::Url(url), OpenOptions::new().read(true).clone())
                    .map_err(|e| format!("Can't open the picked file: {e}"))?;
                let name = name_of(&src, uri, i);
                let mut dest = dir.join(&name);
                if dest.exists() {
                    dest = dir.join(format!("{} {name}", i + 1));
                }
                let mut file = std::fs::File::create(&dest).map_err(|e| e.to_string())?;
                std::io::copy(&mut src, &mut file).map_err(|e| format!("Copying {name}: {e}"))?;
                out.push(dest);
            }
            Ok(out)
        })
        .await
        .map_err(|e| e.to_string())?
    }

    /// The file's name: from the real path behind the descriptor, else the URI's last part, else "file N".
    fn name_of(file: &std::fs::File, uri: &str, i: usize) -> String {
        use std::os::fd::AsRawFd;
        let real = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).ok();
        let from_link = real.as_deref().filter(|p| p.is_absolute() && p.starts_with("/storage")).and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned());
        from_link.or_else(|| name_from_uri(uri)).unwrap_or_else(|| format!("file {}", i + 1))
    }

    pub(super) fn name_from_uri(uri: &str) -> Option<String> {
        let last = uri.rsplit('/').next()?;
        let decoded = percent_encoding::percent_decode_str(last).decode_utf8_lossy();
        let name = decoded.rsplit(['/', ':']).next()?.trim();
        (!name.is_empty() && name != "." && name != "..").then(|| name.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::{empty_dirs, launch_paths};

    #[test]
    fn empty_dirs_counts_only_folders_without_files_below() {
        let dirs = ["a", "a/b", "a/empty", "ab"].map(String::from);
        assert_eq!(empty_dirs(&dirs, ["a/b/c.txt", "top.txt"].into_iter()), 2);
    }

    #[test]
    fn launch_paths_keeps_existing_paths_resolved_against_cwd() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.txt"), b"a").unwrap();
        std::fs::create_dir(tmp.path().join("dir")).unwrap();
        let abs = tmp.path().join("a.txt").to_string_lossy().into_owned();
        let args = ["beamer-desktop", "a.txt", "dir", "--flag", "missing.txt", &abs].map(String::from);
        let got = launch_paths(args, tmp.path());
        assert_eq!(got, [tmp.path().join("a.txt"), tmp.path().join("dir"), tmp.path().join("a.txt")]);
    }
}
