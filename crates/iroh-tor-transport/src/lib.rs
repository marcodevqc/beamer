//! Tor hidden service utilities for iroh.
//!
//! This crate provides utilities for creating Tor hidden services that can be used
//! as a custom transport for iroh networking.
//!
//! Beamer fork (T32): Tor runs in-process through arti instead of a tor daemon's control and SOCKS ports.

use std::{
    collections::HashMap,
    future::Future,
    io,
    num::NonZeroUsize,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
};

use bytes::Bytes;
use iroh::{
    EndpointId, SecretKey, TransportAddr,
    address_lookup::{self, AddressLookup, EndpointData, EndpointInfo, Item},
    endpoint::{
        Builder,
        presets::{Minimal, Preset},
        transports::{CustomEndpoint, CustomSender, CustomTransport, RecvInfo, Transmit},
    },
};
use iroh_base::CustomAddr;
use n0_error::{e, stack_error};
use n0_future::{boxed::BoxFuture, stream};
use n0_watcher::Watchable;
use futures::StreamExt;
use safelog::DisplayRedacted;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::Mutex,
};
use tor_cell::relaycell::msg::Connected;
use tor_hscrypto::pk::{HsId, HsIdKeypair};
use tor_hsservice::{HsNickname, RunningOnionService, config::OnionServiceConfigBuilder};
use tor_llcrypto::pk::ed25519;
use tor_proto::stream::IncomingStreamRequest;

pub use arti_client::{TorClient, config::TorClientConfigBuilder};
pub use tor_rtcompat::PreferredRuntime;

/// Starts Tor in this process and waits until it can build circuits.
///
/// `dirs` is (state, cache); `None` uses arti's default directories. Onion-service keys are kept in
/// memory only: each service is under its endpoint's key, which is made fresh per bind anyway.
///
/// # Errors
///
/// If the configuration is refused or Tor can't bootstrap.
pub async fn bootstrap(
    dirs: Option<(&std::path::Path, &std::path::Path)>,
) -> Result<Arc<TorClient<PreferredRuntime>>, Box<dyn std::error::Error + Send + Sync>> {
    let mut builder = match dirs {
        Some((state, cache)) => TorClientConfigBuilder::from_directories(state, cache),
        None => TorClientConfigBuilder::default(),
    };
    builder
        .storage()
        .keystore()
        .primary()
        .kind(tor_config::ExplicitOrAuto::Explicit(tor_keymgr::config::ArtiKeystoreKind::Ephemeral));
    Ok(TorClient::create_bootstrapped(builder.build()?).await?)
}

/// One relay on a Tor circuit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hop {
    /// The relay's self-chosen name from the consensus; empty if it isn't in our copy.
    pub nickname: String,
    /// `$` and the hex RSA identity, as Tor Metrics shows it.
    pub fingerprint: String,
    /// ISO 3166-1 alpha-2 code from arti's embedded geoip database (e.g. "DE"); empty if unknown.
    pub country: String,
}

/// The relays of our last circuit to each peer: our half only (guard, middle, rendezvous point);
/// the peer's half is hidden from us by design.
// shortcut: process-wide and keyed by peer, so two local endpoints talking to one peer share an entry; fine for one app.
static CIRCUITS: std::sync::Mutex<Option<HashMap<EndpointId, Vec<Hop>>>> = std::sync::Mutex::new(None);

/// Our half of the Tor circuit to `peer`, once a stream to it is open.
pub fn circuit_to(peer: EndpointId) -> Option<Vec<Hop>> {
    CIRCUITS.lock().ok()?.as_ref()?.get(&peer).cloned()
}

fn record_circuit(tor: &TorClient<PreferredRuntime>, peer: EndpointId, stream: &arti_client::DataStream) {
    use tor_geoip::HasCountryCode;
    use tor_linkspec::HasRelayIds;
    use tor_proto::client::stream::ClientStreamCtrl;
    let Some(tunnel) = stream.client_stream_ctrl().and_then(|c| c.tunnel()) else { return };
    let netdir = tor.dirmgr().ok().and_then(|d| d.timely_netdir().ok());
    let Some(path) = tunnel.all_paths().into_iter().next() else { return };
    // The last hop is the onion service's virtual hop, which has no relay behind it.
    let hops = path
        .iter()
        .filter_map(|e| e.as_chan_target())
        .map(|t| {
            let relay = netdir.as_ref().and_then(|d| d.by_ids(t));
            Hop {
                nickname: relay.as_ref().map(|r| r.rs().nickname().to_string()).unwrap_or_default(),
                fingerprint: t.rsa_identity().map(|id| id.to_string()).unwrap_or_default(),
                country: relay.and_then(|r| r.country_code()).map(|c| c.as_ref().to_string()).unwrap_or_default(),
            }
        })
        .collect();
    if let Ok(mut map) = CIRCUITS.lock() {
        map.get_or_insert_with(HashMap::new).insert(peer, hops);
    }
}

/// A Tor stream: an arti `DataStream` in the app, a plain TCP stream in tests.
pub(crate) trait Duplex: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Duplex for T {}
pub(crate) type Stream = Box<dyn Duplex>;

/// Errors that can occur when building a Tor transport.
#[stack_error(derive, add_meta)]
#[non_exhaustive]
pub enum BuildError {
    #[error("Failed to start the onion service")]
    LaunchOnion {
        #[error(std_err)]
        source: arti_client::Error,
    },
    #[error("Onion services are disabled in the Tor configuration")]
    Disabled {},
    #[error("The onion service wasn't reachable within {secs} s")]
    Unreachable { secs: u64 },
}

/// Convert an iroh SecretKey to a Tor v3 secret key.
/// The iroh key as a Tor key: both are ed25519, so the public halves (and so the onion address) are the same.
fn expanded_key(key: &SecretKey) -> ed25519::ExpandedKeypair {
    ed25519::ExpandedKeypair::from(&ed25519::Keypair::from_bytes(&key.to_bytes()))
}

/// Get the onion address for an iroh `EndpointId` (public key only).
///
pub(crate) fn onion_address_from_endpoint(endpoint: EndpointId) -> String {
    HsId::from(*endpoint.as_bytes()).display_unredacted().to_string()
}

/// A packet carried over the Tor stream transport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TorPacket {
    /// Source endpoint id (32 bytes).
    pub from: EndpointId,
    /// Raw packet payload.
    pub data: Bytes,
    /// Segment size to split up data (optional).
    pub segment_size: Option<u16>,
}

const FLAG_SEGMENT_SIZE: u8 = 0x01;
/// Largest frame a peer may send: a full GSO batch (max_transmit_segments × u16 segment size).
const MAX_PACKET_LEN: usize = MAX_TRANSMIT_SEGMENTS * u16::MAX as usize;
const MAX_TRANSMIT_SEGMENTS: usize = 32;
/// Transport id for the Tor user transport.
const TOR_USER_TRANSPORT_ID: u64 = 0x544f52;

/// Build a user transport address for the Tor transport.
fn tor_user_addr(endpoint: EndpointId) -> CustomAddr {
    CustomAddr::from_parts(TOR_USER_TRANSPORT_ID, endpoint.as_bytes())
}

/// Discovery service that maps any `EndpointId` to its Tor user transport address.
#[derive(Debug, Clone)]
struct TorAddressLookup;

impl AddressLookup for TorAddressLookup {
    fn resolve(
        &self,
        endpoint_id: EndpointId,
    ) -> Option<n0_future::boxed::BoxStream<Result<Item, address_lookup::Error>>> {
        let info = EndpointInfo {
            endpoint_id,
            data: EndpointData::new(vec![TransportAddr::Custom(tor_user_addr(endpoint_id))]),
        };
        Some(Box::pin(stream::once(Ok(Item::new(
            info,
            "tor-user-addr",
            None,
        )))))
    }
}

fn parse_user_addr(addr: &CustomAddr) -> io::Result<EndpointId> {
    if addr.id() != TOR_USER_TRANSPORT_ID {
        return Err(io::Error::other("unexpected transport id"));
    }
    let data = addr.data();
    if data.len() != 32 {
        return Err(io::Error::other("unexpected endpoint id length"));
    }
    let bytes: [u8; 32] = data
        .try_into()
        .map_err(|_| io::Error::other("endpoint id bytes"))?;
    EndpointId::from_bytes(&bytes).map_err(io::Error::other)
}

/// Read a single packet from a stream. Returns `Ok(None)` on clean EOF.
pub(crate) async fn read_tor_packet<R: AsyncRead + Unpin>(
    reader: &mut R,
) -> io::Result<Option<TorPacket>> {
    let mut flags = [0u8; 1];
    let mut read = 0usize;
    while read < flags.len() {
        let n = reader.read(&mut flags[read..]).await?;
        if n == 0 {
            return Ok(None);
        }
        read += n;
    }

    let mut from_bytes = [0u8; 32];
    reader.read_exact(&mut from_bytes).await?;
    let from = EndpointId::from_bytes(&from_bytes)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

    let segment_size = if flags[0] & FLAG_SEGMENT_SIZE != 0 {
        let mut size_bytes = [0u8; 2];
        reader.read_exact(&mut size_bytes).await?;
        Some(u16::from_be_bytes(size_bytes))
    } else {
        None
    };

    let mut len_bytes = [0u8; 4];
    reader.read_exact(&mut len_bytes).await?;
    let len = u32::from_be_bytes(len_bytes) as usize;
    // The length comes from whoever reached our onion address: cap it before allocating.
    if len > MAX_PACKET_LEN {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "tor packet too large"));
    }

    let mut data = vec![0u8; len];
    reader.read_exact(&mut data).await?;

    Ok(Some(TorPacket {
        from,
        data: Bytes::from(data),
        segment_size,
    }))
}

/// Write a single packet to a stream.
pub(crate) async fn write_tor_packet<W: AsyncWrite + Unpin>(
    writer: &mut W,
    packet: &TorPacket,
) -> io::Result<()> {
    let mut flags = 0u8;
    if packet.segment_size.is_some() {
        flags |= FLAG_SEGMENT_SIZE;
    }
    writer.write_all(&[flags]).await?;
    writer.write_all(packet.from.as_bytes()).await?;
    if let Some(segment_size) = packet.segment_size {
        writer.write_all(&segment_size.to_be_bytes()).await?;
    }
    let len = u32::try_from(packet.data.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "packet too large"))?;
    writer.write_all(&len.to_be_bytes()).await?;
    writer.write_all(&packet.data).await?;
    writer.flush().await?;
    Ok(())
}

/// A service that reads framed packets from a stream and dispatches them to a channel.
#[derive(Clone)]
pub(crate) struct TorPacketService {
    sender: tokio::sync::mpsc::Sender<TorPacket>,
}

impl TorPacketService {
    /// Create a new service with the given handler.
    pub(crate) fn new(sender: tokio::sync::mpsc::Sender<TorPacket>) -> Self {
        Self { sender }
    }

    /// Handle packets on a single stream until EOF.
    pub(crate) async fn handle_stream(&self, mut stream: Stream) -> io::Result<()> {
        // One stream, one sender: a frame claiming another id than the first ends the stream.
        // shortcut: the first id is still unproven (QUIC's handshake authenticates the peer, not this
        // label); add a signed challenge if the label is ever trusted for more than routing replies.
        let mut first = None;
        while let Some(packet) = read_tor_packet(&mut stream).await? {
            if *first.get_or_insert(packet.from) != packet.from {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "tor stream changed its sender id"));
            }
            let _ = self.sender.send(packet).await;
        }
        Ok(())
    }
}

/// IO for Tor-backed streams.
pub(crate) struct TorStreamIo {
    accept: Box<dyn Fn() -> BoxFuture<io::Result<Stream>> + Send + Sync>,
    connect: Box<dyn Fn(EndpointId) -> BoxFuture<io::Result<Stream>> + Send + Sync>,
}

impl TorStreamIo {
    /// Create a new IO wrapper from accept/connect functions.
    pub(crate) fn new<Accept, Connect, AcceptFut, ConnectFut>(
        accept: Accept,
        connect: Connect,
    ) -> Self
    where
        Accept: Fn() -> AcceptFut + Send + Sync + 'static,
        AcceptFut: Future<Output = io::Result<Stream>> + Send + 'static,
        Connect: Fn(EndpointId) -> ConnectFut + Send + Sync + 'static,
        ConnectFut: Future<Output = io::Result<Stream>> + Send + 'static,
    {
        Self {
            accept: Box::new(move || Box::pin(accept())),
            connect: Box::new(move |endpoint| Box::pin(connect(endpoint))),
        }
    }

    /// Connect to the remote endpoint's stream transport.
    fn connect(&self, endpoint: EndpointId) -> BoxFuture<io::Result<Stream>> {
        (self.connect)(endpoint)
    }

    /// Accept the next incoming stream.
    fn accept(&self) -> BoxFuture<io::Result<Stream>> {
        (self.accept)()
    }
}

/// Packet writer that reuses per-endpoint streams.
pub(crate) struct TorPacketSender {
    io: Arc<TorStreamIo>,
    streams: Mutex<HashMap<EndpointId, Arc<Mutex<Stream>>>>,
}

impl TorPacketSender {
    /// Create a new sender with the provided connector.
    pub(crate) fn new(io: Arc<TorStreamIo>) -> Self {
        Self {
            io,
            streams: Mutex::new(HashMap::new()),
        }
    }

    /// Send a packet to the given endpoint, reusing an existing stream when available.
    pub(crate) async fn send(&self, to: EndpointId, packet: &TorPacket) -> io::Result<()> {
        let stream = self.get_or_connect(to).await?;
        let mut guard = stream.lock().await;
        match write_tor_packet(&mut *guard, packet).await {
            Ok(()) => Ok(()),
            Err(err) => {
                drop(guard);
                self.streams.lock().await.remove(&to);
                Err(err)
            }
        }
    }

    async fn get_or_connect(&self, to: EndpointId) -> io::Result<Arc<Mutex<Stream>>> {
        if let Some(existing) = self.streams.lock().await.get(&to).cloned() {
            return Ok(existing);
        }

        let stream = self.io.connect(to).await?;
        let stream = Arc::new(Mutex::new(stream));

        let mut guard = self.streams.lock().await;
        Ok(guard.entry(to).or_insert_with(|| stream.clone()).clone())
    }

    /// Close and remove a cached stream for the given endpoint.
    #[allow(dead_code)]
    pub(crate) async fn close(&self, to: EndpointId) -> io::Result<()> {
        let stream = self.streams.lock().await.remove(&to);
        if let Some(stream) = stream {
            let mut guard = stream.lock().await;
            guard.shutdown().await?;
        }
        Ok(())
    }

    /// Close and remove all cached streams.
    #[allow(dead_code)]
    pub(crate) async fn close_all(&self) -> io::Result<()> {
        let streams: Vec<_> = self.streams.lock().await.drain().map(|(_, v)| v).collect();
        for stream in streams {
            let mut guard = stream.lock().await;
            guard.shutdown().await?;
        }
        Ok(())
    }
}

const DEFAULT_RECV_CAPACITY: usize = 64 * 1024;
const DEFAULT_ONION_PORT: u16 = 9999;
/// How long `build` waits for the service's descriptor to be published (measured 5-15 s).
const PUBLISH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// Builder for [`TorCustomTransport`].
///
/// # Defaults
///
/// - Onion service port: 9999
#[derive(Clone, Default)]
pub struct TorCustomTransportBuilder {
    onion_port: u16,
}

impl TorCustomTransportBuilder {
    /// Set the onion service port (default: 9999).
    pub fn onion_port(mut self, port: u16) -> Self {
        self.onion_port = port;
        self
    }

    /// Build the transport: hosts this endpoint's onion service on `tor` and reaches peers' through it.
    ///
    /// # Errors
    ///
    /// Returns an error if the onion service can't be launched.
    pub async fn build(
        self,
        tor: Arc<TorClient<PreferredRuntime>>,
        secret_key: SecretKey,
    ) -> Result<Arc<TorCustomTransport>, BuildError> {
        let local_id = secret_key.public();

        // The service key is the iroh key, so a peer derives our onion address from the endpoint id alone.
        // A fresh nickname per service: arti refuses a second key under a nickname it already holds one for.
        // A counter, not the id, because arti names state directories after it.
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let config = OnionServiceConfigBuilder::default()
            .nickname(HsNickname::new(format!("beamer-{n}")).expect("a valid nickname"))
            .build()
            .expect("nickname is the only required field");
        let (service, requests) = tor
            .launch_onion_service_with_hsid(config, HsIdKeypair::from(expanded_key(&secret_key)))
            .map_err(|err| e!(BuildError::LaunchOnion, err))?
            .ok_or_else(|| e!(BuildError::Disabled))?;
        // A peer that looks the service up before its descriptor is published fails, so only hand it out once it is.
        let mut status = service.status_events();
        let published = async {
            if !service.status().state().is_fully_reachable() {
                while let Some(s) = status.next().await {
                    if s.state().is_fully_reachable() {
                        break;
                    }
                }
            }
        };
        tokio::time::timeout(PUBLISH_TIMEOUT, published)
            .await
            .map_err(|_| e!(BuildError::Unreachable { secs: PUBLISH_TIMEOUT.as_secs() }))?;
        tracing::info!("Hidden service published: {}", onion_address_from_endpoint(local_id));

        let onion_port = self.onion_port;
        let (incoming, accepted) = tokio::sync::mpsc::channel::<Stream>(16);
        // Ends when the service is dropped (its request stream closes).
        tokio::spawn(async move {
            let mut requests = std::pin::pin!(tor_hsservice::handle_rend_requests(requests));
            while let Some(request) = requests.next().await {
                let incoming = incoming.clone();
                tokio::spawn(async move {
                    if !matches!(request.request(), IncomingStreamRequest::Begin(b) if b.port().get() == onion_port) {
                        let _ = request.shutdown_circuit();
                        return;
                    }
                    if let Ok(stream) = request.accept(Connected::new_empty()).await {
                        let _ = incoming.send(Box::new(stream)).await;
                    }
                });
            }
        });

        let accepted = Arc::new(Mutex::new(accepted));
        let io = Arc::new(TorStreamIo::new(
            move || {
                let accepted = accepted.clone();
                async move { accepted.lock().await.recv().await.ok_or_else(|| io::Error::other("onion service stopped")) }
            },
            move |endpoint| {
                let tor = tor.clone();
                async move {
                    let onion = onion_address_from_endpoint(endpoint);
                    let stream = tor.connect((onion.as_str(), onion_port)).await.map_err(io::Error::other)?;
                    record_circuit(&tor, endpoint, &stream);
                    Ok(Box::new(stream) as Stream)
                }
            },
        ));

        Ok(Arc::new(TorCustomTransport { local_id, io, service: Some(service) }))
    }
}

/// A Tor-backed user transport factory for iroh.
///
/// This holds the configuration and IO for the Tor transport. The actual
/// transport instance is created when iroh calls `bind()` during endpoint setup.
///
/// Use `TorCustomTransport::builder()` to create and configure.
///
/// # Example
///
/// ```ignore
/// let transport = TorCustomTransport::builder(secret_key).build().await;
///
/// Endpoint::builder(transport.preset())
///     .secret_key(secret_key)
///     .bind()
///     .await?
/// ```
#[derive(Clone)]
pub struct TorCustomTransport {
    local_id: EndpointId,
    io: Arc<TorStreamIo>,
    /// Handed to each endpoint bound from this transport, which keeps the service up.
    service: Option<Arc<RunningOnionService>>,
}

impl TorCustomTransport {
    /// Create a builder for configuring a Tor user transport.
    pub fn builder() -> TorCustomTransportBuilder {
        TorCustomTransportBuilder {
            onion_port: DEFAULT_ONION_PORT,
        }
    }

    /// A transport over custom IO (local TCP instead of Tor), for tests.
    #[cfg(test)]
    pub(crate) fn with_io(local_id: EndpointId, io: Arc<TorStreamIo>) -> Arc<Self> {
        Arc::new(Self { local_id, io, service: None })
    }

    /// Returns a discovery service for this transport.
    ///
    /// The discovery service maps any `EndpointId` to its Tor user transport address.
    pub fn discovery(&self) -> impl AddressLookup {
        TorAddressLookup
    }

    /// Returns a preset that configures an endpoint to use this Tor transport.
    ///
    /// The preset adds the Tor user transport factory and discovery service.
    ///
    /// # Example
    ///
    /// ```ignore
    /// let transport = TorCustomTransport::builder(sk.clone()).build().await;
    ///
    /// Endpoint::builder(transport.preset())
    ///     .secret_key(sk)
    ///     .bind()
    ///     .await?
    /// ```
    pub fn preset(self: &Arc<Self>) -> impl Preset {
        TorPreset {
            factory: self.clone(),
        }
    }
}

impl std::fmt::Debug for TorCustomTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TorCustomTransport")
            .field("local_id", &self.local_id)
            .finish()
    }
}

impl CustomTransport for TorCustomTransport {
    fn bind(&self) -> io::Result<Box<dyn CustomEndpoint>> {
        let (tx, rx) = tokio::sync::mpsc::channel(DEFAULT_RECV_CAPACITY);
        let service = TorPacketService::new(tx);
        let sender = Arc::new(TorPacketSender::new(self.io.clone()));
        let watchable = Watchable::new(vec![tor_user_addr(self.local_id)]);

        let io = self.io.clone();
        tokio::spawn(async move {
            loop {
                match io.accept().await {
                    Ok(stream) => {
                        let service = service.clone();
                        tokio::spawn(async move {
                            let _ = service.handle_stream(stream).await;
                        });
                    }
                    Err(err) => {
                        tracing::warn!("Tor accept loop stopped: {err:#}");
                        break;
                    }
                }
            }
        });

        Ok(Box::new(TorCustomEndpoint {
            local_id: self.local_id,
            _service: self.service.clone(),
            watchable,
            receiver: rx,
            sender,
        }))
    }
}

/// Internal preset for configuring an iroh endpoint to use the Tor transport.
struct TorPreset {
    factory: Arc<dyn CustomTransport>,
}

impl Preset for TorPreset {
    fn apply(self, builder: Builder) -> Builder {
        // `Minimal` sets the mandatory crypto provider (ring or aws-lc-rs,
        // depending on the enabled iroh tls feature). The rest is Tor-specific.
        Minimal
            .apply(builder)
            .clear_ip_transports()
            .clear_relay_transports()
            .clear_address_lookup()
            .add_custom_transport(self.factory)
            .address_lookup(TorAddressLookup)
    }
}

/// Active Tor user endpoint created by [`TorCustomTransport::bind()`].
///
/// This is the actual endpoint that handles sending and receiving packets.
/// Note: The control connection (and thus the hidden service) is kept alive by
/// the `Arc<TorCustomTransport>` that the user holds. The user must keep it alive
/// for the lifetime of the endpoint.
struct TorCustomEndpoint {
    local_id: EndpointId,
    /// The onion service lives exactly as long as the endpoint that uses it.
    _service: Option<Arc<RunningOnionService>>,
    watchable: Watchable<Vec<CustomAddr>>,
    receiver: tokio::sync::mpsc::Receiver<TorPacket>,
    sender: Arc<TorPacketSender>,
}

impl std::fmt::Debug for TorCustomEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TorCustomEndpoint")
            .field("local_id", &self.local_id)
            .finish()
    }
}

struct TorCustomSender {
    local_id: EndpointId,
    sender: Arc<TorPacketSender>,
}

impl std::fmt::Debug for TorCustomSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TorCustomSender")
            .field("local_id", &self.local_id)
            .finish()
    }
}

impl CustomSender for TorCustomSender {
    fn is_valid_send_addr(&self, addr: &CustomAddr) -> bool {
        addr.id() == TOR_USER_TRANSPORT_ID && addr.data().len() == 32
    }

    fn poll_send(
        &self,
        _cx: &mut std::task::Context,
        dst: &CustomAddr,
        _src: Option<&CustomAddr>,
        transmit: &Transmit<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        let to = parse_user_addr(dst).map_err(io::Error::other)?;
        let segment_size = transmit
            .segment_size
            .map(|size| u16::try_from(size).map_err(|_| io::Error::other("segment size too large")))
            .transpose()?;
        let chunk_size = segment_size
            .map(|s| s as usize)
            .unwrap_or(transmit.contents.len().max(1));

        for chunk in transmit.contents.chunks(chunk_size) {
            let packet = TorPacket {
                from: self.local_id,
                data: Bytes::copy_from_slice(chunk),
                segment_size,
            };
            let sender = self.sender.clone();
            tokio::spawn(async move {
                let _ = sender.send(to, &packet).await;
            });
        }

        std::task::Poll::Ready(Ok(()))
    }
}

impl CustomEndpoint for TorCustomEndpoint {
    fn watch_local_addrs(&self) -> n0_watcher::Direct<Vec<CustomAddr>> {
        self.watchable.watch()
    }

    fn create_sender(&self) -> Arc<dyn CustomSender> {
        Arc::new(TorCustomSender {
            local_id: self.local_id,
            sender: self.sender.clone(),
        })
    }

    fn max_transmit_segments(&self) -> NonZeroUsize {
        NonZeroUsize::new(MAX_TRANSMIT_SEGMENTS).unwrap()
    }

    fn poll_recv(
        &mut self,
        cx: &mut std::task::Context,
        bufs: &mut [io::IoSliceMut<'_>],
        metas: &mut [noq_udp::RecvMeta],
        recv_infos: &mut [RecvInfo],
    ) -> std::task::Poll<io::Result<usize>> {
        let n = bufs.len().min(metas.len()).min(recv_infos.len());
        if n == 0 {
            return std::task::Poll::Ready(Ok(0));
        }

        let mut filled = 0usize;
        while filled < n {
            match self.receiver.poll_recv(cx) {
                std::task::Poll::Pending => {
                    if filled == 0 {
                        return std::task::Poll::Pending;
                    }
                    break;
                }
                std::task::Poll::Ready(None) => {
                    return std::task::Poll::Ready(Err(io::Error::other("packet channel closed")));
                }
                std::task::Poll::Ready(Some(packet)) => {
                    if bufs[filled].len() < packet.data.len() {
                        continue;
                    }
                    bufs[filled][..packet.data.len()].copy_from_slice(&packet.data);
                    metas[filled].len = packet.data.len();
                    metas[filled].stride = packet
                        .segment_size
                        .map(|s| s as usize)
                        .unwrap_or(packet.data.len());
                    recv_infos[filled] = RecvInfo::new(tor_user_addr(packet.from), None);
                    filled += 1;
                }
            }
        }

        if filled > 0 {
            std::task::Poll::Ready(Ok(filled))
        } else {
            std::task::Poll::Pending
        }
    }
}

#[cfg(test)]
mod tests;
