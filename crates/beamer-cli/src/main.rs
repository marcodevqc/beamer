//! `beamer send` / `beamer receive` (spec: Surfaces, T08).

use std::io::{BufRead, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use beamer_core::net::{self, Mode, Net, RelayUrl};
use beamer_core::transfer::{Event, Offer, OnClash, PathInfo, Receiver, Sender, TorRelay, available_space, fingerprint, parse_ticket};
use clap::{Args, CommandFactory, Parser, Subcommand};

#[derive(Parser)]
#[command(name = "beamer", version, about = "Send files of any size straight to another computer, end-to-end encrypted.")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Share files and folders, or a text message; prints a ticket for the receiver.
    Send {
        #[arg(required_unless_present = "text", conflicts_with = "text")]
        paths: Vec<PathBuf>,
        /// Send this text instead of files (`-` reads stdin). The receiver reads it with the offer.
        #[arg(long)]
        text: Option<String>,
        /// Leave out files and folders with these names (case-insensitive, comma-separated or repeated;
        /// `*.log` matches by suffix), e.g. --exclude .git,node_modules,'*.tmp'
        #[arg(long, value_delimiter = ',')]
        exclude: Vec<String>,
        /// Also print the beam:// link as a QR code.
        #[arg(long)]
        qr: bool,
        /// Keep serving after the first receiver finishes (default: one-time ticket).
        #[arg(long)]
        keep_sharing: bool,
        /// Stop letting in new receivers after this long, e.g. 30m, 2h, 1d (a download already started finishes).
        #[arg(long, value_parser = parse_duration)]
        expire: Option<Duration>,
        /// Send JPEG/PNG/WebP photos without their metadata (location, camera, dates); the image data
        /// and the file on this computer are unchanged.
        #[arg(long)]
        strip_metadata: bool,
        /// fast: direct, relay fallback. private: always through the relay, your IP stays out of the
        /// ticket. anonymous: through Tor on both sides (slow; Tor is built in).
        #[arg(long, default_value = "fast", value_parser = parse_mode)]
        mode: Mode,
        #[command(flatten)]
        net: NetArgs,
    },
    /// Receive a share from its ticket or beam:// link. Run it again after an interruption to resume.
    /// The share's mode comes from the ticket.
    Receive {
        ticket: String,
        /// Destination folder.
        #[arg(long, default_value = ".")]
        to: PathBuf,
        /// Accept without asking.
        #[arg(long)]
        yes: bool,
        /// Never let file data go through a relay; fail if no direct path is found.
        #[arg(long)]
        direct_only: bool,
        /// Replace files that already exist in the destination (once the new ones are verified).
        #[arg(long, conflicts_with = "keep_both")]
        overwrite: bool,
        /// Keep files that already exist; save the new ones as `name (1).ext`.
        #[arg(long)]
        keep_both: bool,
        #[command(flatten)]
        net: NetArgs,
    },
    /// Print a shell completion script, e.g. `beamer completions fish > ~/.config/fish/completions/beamer.fish`.
    Completions { shell: clap_complete::Shell },
}

#[derive(Args)]
struct NetArgs {
    /// Your own relay (https://…) instead of the public n0 relays.
    #[arg(long, value_parser = |s: &str| net::parse_relay(s).map_err(|e| e.to_string()))]
    relay: Option<RelayUrl>,
}

impl NetArgs {
    fn net(self, mode: Mode) -> Net {
        Net { mode, relay: self.relay, tor_dir: None, announce: false }
    }
}

fn parse_duration(s: &str) -> Result<Duration, String> {
    let unit = match s.chars().last() {
        Some('s') => 1,
        Some('m') => 60,
        Some('h') => 3600,
        Some('d') => 86_400,
        _ => return Err("expected a number then s, m, h or d, e.g. 30m".into()),
    };
    match s[..s.len() - 1].parse::<u64>() {
        Ok(n) if n > 0 => n.checked_mul(unit).map(Duration::from_secs).ok_or_else(|| "too long".into()),
        _ => Err("expected a number then s, m, h or d, e.g. 30m".into()),
    }
}

fn parse_mode(s: &str) -> Result<Mode, String> {
    match s {
        "fast" => Ok(Mode::Fast),
        "private" => Ok(Mode::Private),
        "anonymous" => Ok(Mode::Anonymous),
        _ => Err("expected fast, private or anonymous".into()),
    }
}

/// One line per mode: what the other side and the relay can see.
fn describe(mode: Mode) -> &'static str {
    match mode {
        Mode::Fast => "Fast: direct when possible, relay fallback. Anyone with the ticket sees the sender's IP; the two computers see each other's.",
        Mode::Private => "Private: always through the relay. The receiver never learns the sender's IP; the relay sees both.",
        Mode::Anonymous => "Anonymous, through Tor. Neither computer nor any relay learns either IP. Slow: 0.27 MB/s in our test across the Tor network.",
    }
}

#[tokio::main]
async fn main() {
    let result = match Cli::parse().command {
        Command::Send { paths, text, exclude, qr, keep_sharing, expire, strip_metadata, mode, net } => {
            send(What { paths, text, exclude, strip_metadata }, keep_sharing, expire, qr, &net.net(mode)).await
        }
        Command::Completions { shell } => {
            let mut script = Vec::new();
            clap_complete::generate(shell, &mut Cli::command(), "beamer", &mut script);
            // A closed pipe (`| head`) is not an error worth a panic.
            std::io::stdout().write_all(&script).ok();
            Ok(())
        }
        Command::Receive { ticket, to, yes, direct_only, overwrite, keep_both, net } => {
            let on_clash = if overwrite {
                OnClash::Replace
            } else if keep_both {
                OnClash::KeepBoth
            } else {
                OnClash::Refuse
            };
            receive(&ticket, &to, yes, direct_only, on_clash, net).await
        }
    };
    if let Err(e) = result {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

/// Sender index (hash trees, ~1/256 of the data), per process; never tmpfs, it can be GBs.
fn sender_store_dir() -> PathBuf {
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    cache.join("beamer").join(format!("send-{}", std::process::id()))
}

/// What `send` shares: files and folders, or a text message.
struct What {
    paths: Vec<PathBuf>,
    text: Option<String>,
    exclude: Vec<String>,
    strip_metadata: bool,
}

async fn send(what: What, keep_sharing: bool, expire: Option<Duration>, qr: bool, net: &Net) -> Result<()> {
    let text = match what.text.as_deref() {
        Some("-") => {
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s).context("couldn't read the text from stdin")?;
            Some(s)
        }
        other => other.map(str::to_owned),
    };
    let store_dir = sender_store_dir();
    eprintln!("{}", describe(net.mode));
    if text.is_none() {
        eprintln!("Preparing {} item(s)… (hashing; large files take a while)", what.paths.len());
    }
    let sender = Sender::new(net::bind(&Net { announce: true, ..net.clone() }).await?, &store_dir).await?;
    sender.set_strip_metadata(what.strip_metadata);
    let result = serve(&sender, &what, text, keep_sharing, expire, qr).await;
    sender.shutdown().await.ok();
    std::fs::remove_dir_all(&store_dir).ok();
    result
}

async fn serve(sender: &Sender, what: &What, text: Option<String>, keep_sharing: bool, expire: Option<Duration>, qr: bool) -> Result<()> {
    let share = match text {
        Some(text) => sender.share_text(text, keep_sharing).await?,
        None => sender.share(&what.paths, keep_sharing, &what.exclude).await?,
    };
    for s in &share.skipped {
        eprintln!("skipped {} ({})", s.path, s.reason);
    }
    println!("{}", share.ticket);
    if qr {
        eprintln!("{}", qr_code(&format!("beam://{}", share.ticket))?);
    }
    eprintln!("\nOn the other computer:\n  beamer receive {}\n", share.ticket);
    eprintln!("Fingerprint: {}  (the receiver sees the same code)", fingerprint(sender.endpoint_id()));
    eprintln!(
        "{}",
        if keep_sharing { "Sharing until Ctrl-C." } else { "One-time ticket: stops after the first receiver finishes. Ctrl-C to cancel." }
    );
    share.set_expiry(expire);
    if let Some(after) = expire {
        eprintln!("Expires in {}: no new receivers after that.", fmt_duration(after));
    }
    // Never, without an expiry; a far-future instant keeps the select below simple.
    let expired = tokio::time::sleep(expire.unwrap_or(Duration::from_secs(100 * 365 * 86_400)));
    tokio::pin!(expired);
    let mut done = share.receivers_done();
    let mut connected = share.receiver_connected();
    let (circuit, mut circuit_shown) = (share.receiver_circuit(), Mode::of(share.ticket.addr()) != Mode::Anonymous);
    loop {
        tokio::select! {
            // Our circuit to the receiver is recorded once our stream to its onion opens, shortly after it connects.
            () = tokio::time::sleep(Duration::from_millis(500)), if !circuit_shown && *connected.borrow() => {
                let relays = circuit();
                if !relays.is_empty() {
                    circuit_shown = true;
                    print_circuit(&relays, "receiver");
                }
            }
            // Wakes the loop when a receiver connects, so the branch above can start polling.
            r = connected.changed(), if !circuit_shown => circuit_shown |= r.is_err(),
            () = &mut expired => {
                eprintln!("Expired: no new receivers.");
                // A receiver already downloading may finish; then stop.
                if *connected.borrow() {
                    // shortcut: a receiver that quit without closing counts until the 30 s idle timeout; fine for a CLI.
                    eprintln!("Waiting for the connected receiver to finish… (Ctrl-C to stop now)");
                }
                tokio::select! {
                    r = connected.wait_for(|c| !c) => { r?; }
                    _ = tokio::signal::ctrl_c() => {}
                }
                return Ok(());
            }
            _ = tokio::signal::ctrl_c() => {
                eprintln!("\nStopped sharing.");
                return Ok(());
            }
            changed = done.changed() => {
                changed?;
                let n = *done.borrow();
                eprintln!("Receiver finished ({n} so far).");
                if !keep_sharing {
                    return Ok(());
                }
            }
        }
    }
}

fn print_circuit(relays: &[TorRelay], peer: &str) {
    let hops: Vec<String> = relays
        .iter()
        .map(|r| format!("{} {}{}", r.nickname, r.fingerprint, if r.country.is_empty() { String::new() } else { format!(" ({})", r.country) }))
        .collect();
    eprintln!("\r\x1b[2KTor circuit, our half: you -> {} -> ({peer}'s half, hidden) -> {peer}", hops.join(" -> "));
}

async fn receive(ticket: &str, dest: &Path, yes: bool, direct_only: bool, on_clash: OnClash, net: NetArgs) -> Result<()> {
    let ticket = parse_ticket(ticket)?;
    // Same mode as the sender: a Private or Anonymous share is never fetched over a direct path (R15).
    let mode = Mode::of(ticket.addr());
    eprintln!("{}", describe(mode));
    let receiver = Receiver::new(net::bind(&net.net(mode)).await?).direct_only(direct_only).on_clash(on_clash);
    eprintln!("Connecting{}…", if direct_only { " (direct only, up to 30 s)" } else { "" });
    let offer = receiver
        .fetch_offer(ticket)
        .await
        .context("couldn't get the offer: the sender may have stopped sharing, the share expired, or this one-time ticket was already used")?;
    print_offer(&offer);
    if offer.text.is_some() {
        let text = receiver.take_text(&offer).await?;
        // Piped: the exact text. On a terminal: sender text can't move the cursor or recolour the screen.
        if std::io::stdout().is_terminal() {
            println!("{}", printable(&text));
        } else {
            print!("{text}");
        }
        return Ok(());
    }

    let free = available_space(dest)?;
    if free < offer.space_needed() {
        bail!("not enough free space in {}: needs {}, {} free", dest.display(), human(offer.space_needed()), human(free));
    }
    match offer.existing(dest) {
        0 => {}
        n if on_clash == OnClash::Refuse => {
            let files = if n == 1 { "1 file is" } else { &format!("{n} files are") };
            bail!("{files} already in {}: add --overwrite or --keep-both", dest.display())
        }
        n => eprintln!(
            "{n} file(s) already in {}: {}",
            dest.display(),
            if on_clash == OnClash::Replace { "they will be replaced" } else { "keeping both" }
        ),
    }
    if !yes && !confirm(&format!("Save to {}? [y/N] ", dest.display()))? {
        bail!("declined");
    }

    let mut bar = Bar::new();
    let received = tokio::select! {
        r = receiver.accept(&offer, dest, |e| bar.update(e)) => r?,
        _ = tokio::signal::ctrl_c() => {
            eprintln!("\nInterrupted. Run the same command again to resume.");
            std::process::exit(130);
        }
    };
    bar.finish();
    let took = bar.started.elapsed().as_secs_f64().max(0.001);
    eprintln!(
        "Done: {} in {:.1} s ({}/s){}",
        human(received.downloaded),
        took,
        human((received.downloaded as f64 / took) as u64),
        if received.resumed > 0 { format!(", {} resumed from disk", human(received.resumed)) } else { String::new() }
    );
    Ok(())
}

fn print_offer(offer: &Offer) {
    const SHOWN: usize = 20;
    if let Some(text) = &offer.text {
        eprintln!("Offer: a text message, {}", human(text.len() as u64));
        eprintln!("Fingerprint: {}  (compare with the sender's)", fingerprint(offer.ticket.addr().id));
        return;
    }
    eprintln!("Offer: {} file(s), {}", offer.files.len(), human(offer.total_size()));
    eprintln!("Fingerprint: {}  (compare with the sender's)", fingerprint(offer.ticket.addr().id));
    for f in offer.files.iter().take(SHOWN) {
        eprintln!("  {:>10}  {}", human(f.size), f.name);
    }
    if offer.files.len() > SHOWN {
        eprintln!("  … and {} more", offer.files.len() - SHOWN);
    }
    let empty_dirs = offer.dirs.iter().filter(|d| !offer.files.iter().any(|f| f.name.starts_with(&format!("{d}/")))).count();
    if empty_dirs > 0 {
        eprintln!("  + {empty_dirs} empty folder(s)");
    }
    for s in &offer.skipped {
        // Unvalidated sender text: {:?} escapes terminal control and bidi characters.
        eprintln!("  sender skipped {:?} ({:?})", s.path, s.reason);
    }
}

/// Keeps line breaks and tabs; escapes every other control or bidi-override character.
fn printable(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\n' | '\t' => c.to_string(),
            c if c.is_control() || ('\u{202A}'..='\u{202E}').contains(&c) || ('\u{2066}'..='\u{2069}').contains(&c) => {
                c.escape_unicode().to_string()
            }
            c => c.to_string(),
        })
        .collect()
}

/// Half-height blocks, light on dark, sized for a terminal.
fn qr_code(text: &str) -> Result<String> {
    use qrcode::render::unicode::Dense1x2;
    let code = qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::L)
        .map_err(|e| anyhow::anyhow!("can't draw the QR code: {e:?}"))?;
    Ok(code.render::<Dense1x2>().dark_color(Dense1x2::Light).light_color(Dense1x2::Dark).build())
}

fn confirm(question: &str) -> Result<bool> {
    eprint!("{question}");
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer)?;
    Ok(matches!(answer.trim(), "y" | "Y" | "yes"))
}

/// One status line on stderr, redrawn at most 5×/s.
struct Bar {
    started: Instant,
    drawn: Option<Instant>,
    first: Option<u64>,
    bytes: u64,
    total: u64,
    path: Option<PathInfo>,
    paused: bool,
    circuit_shown: bool,
}

impl Bar {
    fn new() -> Self {
        Self { started: Instant::now(), drawn: None, first: None, bytes: 0, total: 0, path: None, paused: false, circuit_shown: false }
    }

    fn update(&mut self, event: Event) {
        match event {
            Event::Progress(p) => {
                self.first.get_or_insert(p.bytes);
                (self.bytes, self.total, self.paused) = (p.bytes, p.total, false);
            }
            Event::Path(p) => {
                if !self.circuit_shown && !p.circuit.is_empty() {
                    self.circuit_shown = true;
                    print_circuit(&p.circuit, "sender");
                }
                self.path = Some(p)
            }
            Event::Paused => self.paused = true,
        }
        if self.drawn.is_none_or(|t| t.elapsed() >= Duration::from_millis(200)) {
            self.draw();
        }
    }

    fn draw(&mut self) {
        self.drawn = Some(Instant::now());
        let secs = self.started.elapsed().as_secs_f64().max(0.001);
        let rate = (self.bytes - self.first.unwrap_or(0)) as f64 / secs;
        let pct = if self.total == 0 { 100.0 } else { self.bytes as f64 * 100.0 / self.total as f64 };
        let eta = if rate > 0.0 { format!("{:.0} s left", (self.total - self.bytes) as f64 / rate) } else { "…".into() };
        let path = match &self.path {
            _ if self.paused => "PAUSED: relay only, waiting for a direct path".to_string(),
            Some(p) if p.tor => format!("Tor {} ms", p.rtt.as_millis()),
            Some(p) => format!(
                "{} {} {} ms",
                if p.direct { "direct" } else { "relay" },
                if p.ipv6 { "IPv6" } else { "IPv4" },
                p.rtt.as_millis()
            ),
            None => String::new(),
        };
        let filled = (pct / 5.0) as usize;
        eprint!(
            "\r\x1b[2K[{}{}] {pct:5.1}%  {} / {}  {}/s  {eta}  {path}",
            "#".repeat(filled),
            " ".repeat(20 - filled.min(20)),
            human(self.bytes),
            human(self.total),
            human(rate as u64),
        );
        std::io::stderr().flush().ok();
    }

    fn finish(&mut self) {
        self.draw();
        eprintln!();
    }
}

/// `parse_duration` backwards: the largest unit that divides it evenly.
fn fmt_duration(d: Duration) -> String {
    let secs = d.as_secs();
    let (n, unit) = [(86_400, "d"), (3600, "h"), (60, "m")].into_iter().find(|(u, _)| secs.is_multiple_of(*u)).unwrap_or((1, "s"));
    format!("{}{unit}", secs / n)
}

fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 { format!("{bytes} B") } else { format!("{value:.2} {}", UNITS[unit]) }
}

#[cfg(test)]
mod tests {
    use super::{Duration, fmt_duration, human, parse_duration, printable, qr_code};

    #[test]
    fn expiry_durations() {
        assert_eq!(parse_duration("30m"), Ok(Duration::from_secs(1800)));
        assert_eq!(parse_duration("1d"), Ok(Duration::from_secs(86_400)));
        for bad in ["", "m", "0h", "-1h", "2w", "1.5h", "99999999999999999d"] {
            assert!(parse_duration(bad).is_err(), "{bad:?}");
        }
        assert_eq!(fmt_duration(Duration::from_secs(7200)), "2h");
        assert_eq!(fmt_duration(Duration::from_secs(90)), "90s");
    }

    #[test]
    fn printable_escapes_terminal_controls() {
        assert_eq!(printable("a\nb\tc ✓"), "a\nb\tc ✓");
        assert_eq!(printable("\x1b[2J\u{202E}x"), "\\u{1b}[2J\\u{202e}x");
    }

    #[test]
    fn qr_code_fits_a_ticket() {
        let qr = qr_code(&format!("beam://{}", "a".repeat(300))).unwrap();
        assert!(qr.lines().count() > 10);
    }

    #[test]
    fn human_sizes() {
        assert_eq!(human(0), "0 B");
        assert_eq!(human(999), "999 B");
        assert_eq!(human(1_500_000), "1.50 MB");
        assert_eq!(human(500_000_000_000), "500.00 GB");
    }
}
