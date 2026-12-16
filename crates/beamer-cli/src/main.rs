//! `beamer send` / `beamer receive` (spec: Surfaces, T08).

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use beamer_core::net::{self, Mode, Net, RelayUrl};
use beamer_core::transfer::{Event, Offer, PathInfo, Receiver, Sender, available_space, fingerprint, parse_ticket};
use clap::{Args, Parser, Subcommand};

#[derive(Parser)]
#[command(name = "beamer", version, about = "Send files of any size straight to another computer, end-to-end encrypted.")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Share files and folders; prints a ticket for the receiver.
    Send {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// Keep serving after the first receiver finishes (default: one-time ticket).
        #[arg(long)]
        keep_sharing: bool,
        /// fast: direct, relay fallback. private: always through the relay, your IP stays out of the
        /// ticket. anonymous: through Tor on both sides (slow; needs the tor daemon).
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
        #[command(flatten)]
        net: NetArgs,
    },
}

#[derive(Args)]
struct NetArgs {
    /// Your own relay (https://…) instead of the public n0 relays.
    #[arg(long, value_parser = |s: &str| net::parse_relay(s).map_err(|e| e.to_string()))]
    relay: Option<RelayUrl>,
    /// The tor daemon's control port, for anonymous mode.
    #[arg(long, default_value_t = net::TOR_CONTROL_PORT)]
    tor_control_port: u16,
}

impl NetArgs {
    fn net(self, mode: Mode) -> Net {
        Net { mode, relay: self.relay, tor_control_port: Some(self.tor_control_port) }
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
        Mode::Anonymous => "Anonymous, through Tor. Neither computer nor any relay learns either IP. Slow: about 1 MB/s at best.",
    }
}

#[tokio::main]
async fn main() {
    let result = match Cli::parse().command {
        Command::Send { paths, keep_sharing, mode, net } => send(&paths, keep_sharing, &net.net(mode)).await,
        Command::Receive { ticket, to, yes, direct_only, net } => receive(&ticket, &to, yes, direct_only, net).await,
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

async fn send(paths: &[PathBuf], keep_sharing: bool, net: &Net) -> Result<()> {
    let store_dir = sender_store_dir();
    eprintln!("{}", describe(net.mode));
    eprintln!("Preparing {} item(s)… (hashing; large files take a while)", paths.len());
    let sender = Sender::new(net::bind(net).await?, &store_dir).await?;
    let result = serve(&sender, paths, keep_sharing).await;
    sender.shutdown().await.ok();
    std::fs::remove_dir_all(&store_dir).ok();
    result
}

async fn serve(sender: &Sender, paths: &[PathBuf], keep_sharing: bool) -> Result<()> {
    let share = sender.share(paths, keep_sharing).await?;
    for s in &share.skipped {
        eprintln!("skipped {} ({})", s.path, s.reason);
    }
    println!("{}", share.ticket);
    eprintln!("\nOn the other computer:\n  beamer receive {}\n", share.ticket);
    eprintln!("Fingerprint: {}  (the receiver sees the same code)", fingerprint(sender.endpoint_id()));
    eprintln!(
        "{}",
        if keep_sharing { "Sharing until Ctrl-C." } else { "One-time ticket: stops after the first receiver finishes. Ctrl-C to cancel." }
    );
    let mut done = share.receivers_done();
    loop {
        tokio::select! {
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

async fn receive(ticket: &str, dest: &Path, yes: bool, direct_only: bool, net: NetArgs) -> Result<()> {
    let ticket = parse_ticket(ticket)?;
    // Same mode as the sender: a Private or Anonymous share is never fetched over a direct path (R15).
    let mode = Mode::of(ticket.addr());
    eprintln!("{}", describe(mode));
    let receiver = Receiver::new(net::bind(&net.net(mode)).await?).direct_only(direct_only);
    eprintln!("Connecting{}…", if direct_only { " (direct only, up to 30 s)" } else { "" });
    let offer = receiver
        .fetch_offer(ticket)
        .await
        .context("couldn't get the offer: the sender may have stopped sharing, or this one-time ticket was already used")?;
    print_offer(&offer);

    let free = available_space(dest)?;
    if free < offer.space_needed() {
        bail!("not enough free space in {}: needs {}, {} free", dest.display(), human(offer.space_needed()), human(free));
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
}

impl Bar {
    fn new() -> Self {
        Self { started: Instant::now(), drawn: None, first: None, bytes: 0, total: 0, path: None, paused: false }
    }

    fn update(&mut self, event: Event) {
        match event {
            Event::Progress(p) => {
                self.first.get_or_insert(p.bytes);
                (self.bytes, self.total, self.paused) = (p.bytes, p.total, false);
            }
            Event::Path(p) => self.path = Some(p),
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
    use super::human;

    #[test]
    fn human_sizes() {
        assert_eq!(human(0), "0 B");
        assert_eq!(human(999), "999 B");
        assert_eq!(human(1_500_000), "1.50 MB");
        assert_eq!(human(500_000_000_000), "500.00 GB");
    }
}
