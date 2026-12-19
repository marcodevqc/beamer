//! Privacy modes and relays (spec R15, R18, ADR-0005): how an endpoint is bound, and what a ticket's
//! addresses say about the share.

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result, anyhow, ensure};
pub use iroh::RelayUrl;
use iroh::{
    Endpoint, EndpointAddr, RelayMap, RelayMode, TransportAddr,
    endpoint::{Builder, QuicTransportConfig, QuicTransportConfigBuilder, VarInt, presets},
};
use serde::{Deserialize, Serialize};

/// How a share trades speed for privacy. Chosen by the sender; the receiver reads it from the ticket.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Direct path preferred, relay fallback. Both peers see each other's IP.
    #[default]
    Fast,
    /// No IP transports: the ticket holds relay URL + endpoint id, data always crosses the relay.
    Private,
    /// Through Tor onion services on both sides (Tor runs inside the app, arti).
    Anonymous,
}

/// iroh-tor-transport's custom transport id ("TOR"); known here so builds without Tor still read the mode.
const TOR_TRANSPORT_ID: u64 = 0x544F52;
/// How long the first Anonymous bind waits for Tor to bootstrap.
#[cfg(feature = "tor")]
const TOR_BOOTSTRAP_TIMEOUT: Duration = Duration::from_secs(120);

/// Bytes in flight per connection, each way. iroh's default (1.25 MB a stream) is sized for 100 Mbit/s at
/// 100 ms, and iroh-blobs sends each file on one stream, so it capped a far link at ~100 Mbit/s whatever
/// its bandwidth. 64 MiB covers 1 Gbit/s at up to ~500 ms; it's also the most one peer can make us buffer.
const WINDOW: u32 = 64 << 20;

/// iroh's QUIC settings (which keep its hole punching working) with windows sized for fast, far links,
/// and BBRv3 congestion control: Cubic (the default) reads every lost packet as congestion, so 1% loss at
/// 50 ms held it to 3 Mbit/s; BBRv3 moved 374 (rtt_bench, T25).
pub fn transport_config() -> QuicTransportConfig {
    transport_builder().congestion_controller_factory(Arc::new(noq_proto::congestion::Bbr3Config::default())).build()
}

/// `transport_config` before the congestion controller and `build`, for comparisons in rtt_bench.
pub fn transport_builder() -> QuicTransportConfigBuilder {
    QuicTransportConfig::builder()
        .stream_receive_window(VarInt::from_u32(WINDOW))
        .receive_window(VarInt::from_u32(WINDOW))
        .send_window(WINDOW.into())
}
/// How long to wait for a relay before calling it unreachable.
pub const RELAY_TIMEOUT: Duration = Duration::from_secs(10);

impl Mode {
    /// Read from a ticket's addresses: any IP means Fast, a relay only means Private, none (or a Tor
    /// address) means Anonymous: Tor finds the onion service from the endpoint id alone.
    /// Each misreading is stricter, never looser: Fast without IPs reads Private or Anonymous.
    pub fn of(addr: &EndpointAddr) -> Mode {
        if addr.addrs.iter().any(|a| matches!(a, TransportAddr::Custom(c) if c.id() == TOR_TRANSPORT_ID)) {
            Mode::Anonymous
        } else if addr.ip_addrs().next().is_some() {
            Mode::Fast
        } else if addr.relay_urls().next().is_some() {
            Mode::Private
        } else {
            Mode::Anonymous
        }
    }

    /// What an endpoint from `bind` can do. Its sockets are known at once; a Private endpoint has its
    /// relay by the time `bind` returns, a Tor one never lists an address.
    pub(crate) fn of_endpoint(endpoint: &Endpoint) -> Mode {
        if endpoint.bound_sockets().is_empty() { Mode::of(&endpoint.addr()) } else { Mode::Fast }
    }
}

impl std::fmt::Display for Mode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Mode::Fast => "Fast",
            Mode::Private => "Private",
            Mode::Anonymous => "Anonymous",
        })
    }
}

/// Network settings for one endpoint.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Net {
    pub mode: Mode,
    /// The user's own relay (R18), replacing n0's. Not used by Anonymous, which has no relay.
    pub relay: Option<RelayUrl>,
    /// Where Tor keeps its state and directory cache; `None` = arti's default directories.
    pub tor_dir: Option<std::path::PathBuf>,
    /// Fast mode: announce this endpoint on the LAN by mDNS. Senders only; a receiver just looks up.
    pub announce: bool,
}

/// A relay URL from the user: https only, with a host.
pub fn parse_relay(text: &str) -> Result<RelayUrl> {
    let text = text.trim();
    let url: RelayUrl = text.parse().with_context(|| format!("{text:?} is not a URL"))?;
    ensure!(url.scheme() == "https", "the relay URL must start with https://");
    ensure!(url.host_str().is_some_and(|h| !h.is_empty()), "the relay URL has no host");
    Ok(url)
}

pub async fn bind(net: &Net) -> Result<Endpoint> {
    bind_with(net, |b| b).await
}

/// `bind`, with a last change to the builder (tests use it to trust a self-signed relay).
pub async fn bind_with(net: &Net, tweak: impl FnOnce(Builder) -> Builder) -> Result<Endpoint> {
    if net.mode == Mode::Anonymous {
        return bind_tor(net, tweak).await;
    }
    let mut builder = Endpoint::builder(presets::N0).transport_config(transport_config());
    if let Some(url) = &net.relay {
        builder = builder.relay_mode(RelayMode::Custom(RelayMap::from(url.clone())));
    }
    match net.mode {
        Mode::Private => builder = builder.clear_ip_transports(),
        // Finds the other computer on the LAN even when the ticket's addresses are stale (T26). A sender announces
        // its id and addresses to the LAN, which a Fast ticket already gives away; never in Private.
        Mode::Fast => {
            let mdns = iroh_mdns_address_lookup::MdnsAddressLookup::builder().service_name("beamer").advertise(net.announce);
            builder = builder.address_lookup(mdns)
        }
        Mode::Anonymous => unreachable!("bound by bind_tor above"),
    }
    let endpoint = tweak(builder).bind().await?;
    // A Private ticket's only address is the relay, so it must be there before any ticket is made;
    // an own relay is checked up front so a typo fails here, by name.
    if (net.mode == Mode::Private || net.relay.is_some())
        && tokio::time::timeout(RELAY_TIMEOUT, endpoint.online()).await.is_err()
    {
        endpoint.close().await;
        let wait = RELAY_TIMEOUT.as_secs();
        return Err(match &net.relay {
            Some(url) => anyhow!("can't reach the relay {url} (waited {wait} s): check the address and that the relay is running"),
            None => anyhow!("can't reach the n0 relays (waited {wait} s); Private mode needs one. Check the internet connection"),
        });
    }
    Ok(endpoint)
}

/// The process's one Tor client, started by the first Anonymous bind and shared after.
#[cfg(feature = "tor")]
async fn tor_client(net: &Net) -> Result<Arc<iroh_tor_transport::TorClient<iroh_tor_transport::PreferredRuntime>>> {
    static TOR: tokio::sync::OnceCell<Arc<iroh_tor_transport::TorClient<iroh_tor_transport::PreferredRuntime>>> =
        tokio::sync::OnceCell::const_new();
    TOR.get_or_try_init(|| async {
        let dirs = net.tor_dir.as_ref().map(|d| (d.join("state"), d.join("cache")));
        let started = iroh_tor_transport::bootstrap(dirs.as_ref().map(|(s, c)| (s.as_path(), c.as_path())));
        match tokio::time::timeout(TOR_BOOTSTRAP_TIMEOUT, started).await {
            Ok(Ok(tor)) => Ok(tor),
            Ok(Err(e)) => Err(anyhow!("Tor couldn't start: {e}. Nothing was sent.")),
            Err(_) => Err(anyhow!(
                "Tor didn't connect within {} s: check the internet connection, or whether Tor is blocked on this network. Nothing was sent.",
                TOR_BOOTSTRAP_TIMEOUT.as_secs()
            )),
        }
    })
    .await
    .cloned()
}

#[cfg(feature = "tor")]
async fn bind_tor(net: &Net, tweak: impl FnOnce(Builder) -> Builder) -> Result<Endpoint> {
    use iroh_tor_transport::TorCustomTransport;
    let tor = tor_client(net).await?;
    let key = iroh::SecretKey::generate();
    let transport = TorCustomTransport::builder()
        .build(tor, key.clone())
        .await
        .map_err(|e| anyhow!("couldn't start the onion service: {e}. Nothing was sent."))?;
    // The endpoint keeps the transport, and so its onion service, for as long as it lives.
    Ok(tweak(Endpoint::builder(transport.preset()).secret_key(key).transport_config(transport_config())).bind().await?)
}

#[cfg(not(feature = "tor"))]
async fn bind_tor(_: &Net, _: impl FnOnce(Builder) -> Builder) -> Result<Endpoint> {
    anyhow::bail!("this build of Beamer has no Anonymous (Tor) mode; rebuild with the `tor` feature")
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::SecretKey;
    use iroh_base::CustomAddr;

    #[test]
    fn mode_is_read_from_the_addresses() {
        let id = SecretKey::generate().public();
        let relay: RelayUrl = "https://relay.example.com".parse().unwrap();
        let ip = TransportAddr::Ip("192.0.2.1:4433".parse().unwrap());
        let tor = TransportAddr::Custom(CustomAddr::from_parts(TOR_TRANSPORT_ID, id.as_bytes()));
        let addr = |addrs: Vec<TransportAddr>| EndpointAddr::new(id).with_addrs(addrs);
        assert_eq!(Mode::of(&addr(vec![ip.clone(), TransportAddr::Relay(relay.clone())])), Mode::Fast);
        assert_eq!(Mode::of(&addr(vec![TransportAddr::Relay(relay.clone())])), Mode::Private);
        assert_eq!(Mode::of(&addr(vec![])), Mode::Anonymous);
        assert_eq!(Mode::of(&addr(vec![tor.clone()])), Mode::Anonymous);
        // A Tor address wins over anything else in the ticket.
        assert_eq!(Mode::of(&addr(vec![tor, ip])), Mode::Anonymous);
    }
}
