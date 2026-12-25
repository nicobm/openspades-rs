//! High-level client orchestration on top of the ENet transport.
//!
//! This is the Rust port of `NetClient` in `Sources/Client/NetClient.cpp`: it
//! owns the UDP socket, drives the ENet handshake, performs the map download,
//! builds the `World` once the map has been decoded, and dispatches server
//! packets to [`WorldSync`]. The wire codec lives in [`crate::protocol`], the
//! server→client decoder in [`crate::server`] and the client→server builders
//! in [`crate::client`]; this module only wires them together.

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use osp_client::physics::{BlockActionType, HitType, WeaponType};
use osp_client::{GameMapLoader, GameProperties, Grenade, Player, PlayerInput, WeaponInput, World};
use osp_core::error::{CoreError, CoreResult};
use osp_core::math::{IntVector3, Vector3};
use osp_core::server_address::{ProtocolVersion, ServerAddress};
use osp_enet::client::{EnetClient, Event as EnetEvent};

use crate::apply::WorldSync;
use crate::client as outgoing;
use crate::server::{self, ServerPacket};

/// ENet MTU used by the original client.
const DEFAULT_MTU: u32 = 1400;

/// The only extension this client implements: the 128-player extension.
pub const EXTENSION_128_PLAYER: u8 = 192;

/// Extensions implemented by this client, as `(id, version)`.
const IMPLEMENTED_EXTENSIONS: &[(u8, u8)] = &[(EXTENSION_128_PLAYER, 1)];

/// Port of `NetClientStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NetClientStatus {
    NotConnected,
    Connecting,
    ReceivingMap,
    Connected,
}

impl NetClientStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotConnected => "Not connected",
            Self::Connecting => "Connecting",
            Self::ReceivingMap => "Receiving map",
            Self::Connected => "Connected",
        }
    }
}

/// Caller-visible notifications produced while processing server packets.
#[derive(Debug, Clone, PartialEq)]
pub enum NetEvent {
    Chat {
        player_id: u8,
        /// 0 is global chat, 1 is team chat (the wire meanings).
        chat_type: u8,
        text: String,
    },
    Kill {
        victim: u8,
        killer: u8,
        kill_type: u8,
        respawn_time: u8,
    },
    PlayerLeft {
        player_id: u8,
    },
    IntelPickup {
        player_id: u8,
    },
    IntelDrop {
        player_id: u8,
    },
    IntelCapture {
        player_id: u8,
        winning: bool,
    },
    TerritoryCapture {
        territory_id: u8,
        state: u8,
        winning: bool,
    },
    /// The map finished decoding and a `World` is now available.
    MapLoaded,
    Disconnected {
        reason: String,
    },
}

fn raise(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

/// A connected (or connecting) Ace of Spades client.
pub struct NetClient {
    status: NetClientStatus,
    status_string: String,
    protocol: ProtocolVersion,
    properties: GameProperties,

    enet: Option<EnetClient>,
    socket: Option<UdpSocket>,
    clock_start: Instant,

    map_loader: Option<GameMapLoader>,
    map_size: u32,
    map_received: u64,

    world: Option<WorldSync>,
    /// Packets received while the map is downloading and applied afterwards.
    saved_packets: Vec<Vec<u8>>,
    /// Extensions supported by both sides (`id -> version`).
    extensions: BTreeMap<u8, u8>,

    events: Vec<NetEvent>,

    last_player_input: u8,
    last_weapon_input: u8,
}

impl NetClient {
    pub fn new() -> Self {
        Self {
            status: NetClientStatus::NotConnected,
            status_string: NetClientStatus::NotConnected.as_str().to_owned(),
            protocol: ProtocolVersion::V075,
            properties: GameProperties::new(ProtocolVersion::V075),
            enet: None,
            socket: None,
            clock_start: Instant::now(),
            map_loader: None,
            map_size: 0,
            map_received: 0,
            world: None,
            saved_packets: Vec::new(),
            extensions: BTreeMap::new(),
            events: Vec::new(),
            last_player_input: 0,
            last_weapon_input: 0,
        }
    }

    // ------------------------------------------------------------------
    // Connection management
    // ------------------------------------------------------------------

    /// Resolves `address`, opens a UDP socket and starts the ENet handshake.
    ///
    /// The socket is connected to the remote address, so only datagrams from
    /// the server are accepted. Any previous connection is dropped first.
    pub fn connect(&mut self, address: &ServerAddress) -> CoreResult<()> {
        self.disconnect();

        let protocol = address.protocol_version();
        if !matches!(protocol, ProtocolVersion::V075 | ProtocolVersion::V076) {
            return Err(raise("Invalid ProtocolVersion"));
        }

        let enet_address = address.enet_address()?;
        let remote = SocketAddr::V4(SocketAddrV4::new(
            Ipv4Addr::from(enet_address.host.to_ne_bytes()),
            enet_address.port,
        ));

        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        socket.connect(remote)?;

        // ENet uses a random/unique connect ID and carries the protocol
        // version in the CONNECT command's `data` field. pyspades/piqueserver
        // compares `peer.eventData` against its `GAME_VERSION` (3 for 0.75,
        // 4 for 0.76) and kicks the peer on a mismatch.
        let connect_id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| (elapsed.as_nanos() as u32) | 1)
            .unwrap_or(0x1234_5678);
        let mut enet = EnetClient::new(0, 1, DEFAULT_MTU)
            .with_connect_id(connect_id)
            .with_connect_data(protocol as u32);
        let initial = enet.connect();

        self.protocol = protocol;
        self.properties = GameProperties::new(protocol);
        self.extensions.clear();
        self.saved_packets.clear();
        self.world = None;
        self.map_loader = None;
        self.map_size = 0;
        self.map_received = 0;
        self.last_player_input = 0;
        self.last_weapon_input = 0;
        self.clock_start = Instant::now();
        self.socket = Some(socket);
        self.enet = Some(enet);
        self.status = NetClientStatus::Connecting;
        self.status_string = "Connecting to the server".to_owned();

        for datagram in initial {
            self.send_wire(&datagram.write(0))?;
        }
        Ok(())
    }

    /// Drops the connection. A best-effort DISCONNECT datagram is sent first.
    pub fn disconnect(&mut self) {
        let now = self.now_ms();
        if let (Some(enet), Some(socket)) = (self.enet.as_mut(), self.socket.as_ref()) {
            enet.disconnect();
            for wire in enet.poll_transmit(now) {
                let _ = socket.send(&wire);
            }
        }

        self.enet = None;
        self.socket = None;
        self.map_loader = None;
        self.world = None;
        self.saved_packets.clear();
        self.extensions.clear();
        self.map_size = 0;
        self.map_received = 0;
        self.last_player_input = 0;
        self.last_weapon_input = 0;
        self.status = NetClientStatus::NotConnected;
        self.status_string = NetClientStatus::NotConnected.as_str().to_owned();
    }

    /// Receives and processes server events, waiting up to `timeout_ms` for the
    /// first datagram. After that, pending datagrams are drained without
    /// blocking. Dispatched events accumulate in [`NetClient::take_events`].
    pub fn do_events(&mut self, timeout_ms: u32) -> CoreResult<()> {
        if self.status == NetClientStatus::NotConnected {
            return Ok(());
        }

        let Some(socket) = self
            .socket
            .as_ref()
            .and_then(|socket| socket.try_clone().ok())
        else {
            return Ok(());
        };

        // The first read may block for the caller's timeout; later reads only
        // drain what is already queued.
        let mut blocking = timeout_ms > 0;
        if blocking {
            socket.set_nonblocking(false)?;
            socket.set_read_timeout(Some(Duration::from_millis(timeout_ms as u64)))?;
        } else {
            socket.set_nonblocking(true)?;
        }

        let mut buffer = [0u8; 65536];
        loop {
            self.flush_transmit()?;
            if self.status == NetClientStatus::NotConnected {
                break;
            }

            match socket.recv(&mut buffer) {
                Ok(received) => {
                    let now = self.now_ms();
                    let events = match self.enet.as_mut() {
                        Some(enet) => enet.handle_datagram(&buffer[..received], now),
                        None => Vec::new(),
                    };
                    if let Err(error) = self.process_enet_events(events) {
                        self.abort_with_error(&error);
                        return Err(error);
                    }
                    if blocking {
                        socket.set_nonblocking(true)?;
                        blocking = false;
                    }
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    break;
                }
                Err(e) => {
                    let error = CoreError::new(
                        "IOError",
                        format!("Failed to receive from the server: {e}"),
                    );
                    self.abort_with_error(&error);
                    return Err(error);
                }
            }
        }

        socket.set_nonblocking(false)?;
        socket.set_read_timeout(None)?;

        self.flush_transmit()
    }

    // ------------------------------------------------------------------
    // Accessors
    // ------------------------------------------------------------------

    pub fn status(&self) -> NetClientStatus {
        self.status
    }

    pub fn status_string(&self) -> &str {
        &self.status_string
    }

    pub fn is_connected(&self) -> bool {
        self.status == NetClientStatus::Connected
    }

    pub fn protocol_version(&self) -> ProtocolVersion {
        self.protocol
    }

    pub fn properties(&self) -> &GameProperties {
        &self.properties
    }

    /// Extensions negotiated with the server (`id -> version`).
    pub fn extensions(&self) -> &BTreeMap<u8, u8> {
        &self.extensions
    }

    /// The loaded world, once the map download completed.
    pub fn world(&self) -> Option<&World> {
        self.world.as_ref().map(|sync| &sync.world)
    }

    pub fn world_mut(&mut self) -> Option<&mut World> {
        self.world.as_mut().map(|sync| &mut sync.world)
    }

    /// The world together with the client-side packet bookkeeping.
    pub fn world_sync(&self) -> Option<&WorldSync> {
        self.world.as_ref()
    }

    /// Local player slot, valid only after `StateData` was received.
    pub fn local_player_id(&self) -> Option<u8> {
        self.world
            .as_ref()
            .and_then(|sync| sync.world.local_player_index())
            .map(|index| index as u8)
    }

    /// Portion of the map decoded so far, in `[0, 1]`, while receiving it.
    pub fn map_receiving_progress(&self) -> Option<f32> {
        if self.status == NetClientStatus::ReceivingMap {
            self.map_loader.as_ref().map(|loader| loader.get_progress())
        } else {
            None
        }
    }

    /// Size advertised by `MapStart`, in compressed bytes.
    pub fn map_size(&self) -> u32 {
        self.map_size
    }

    /// Compressed map bytes received so far.
    pub fn map_received_bytes(&self) -> u64 {
        self.map_received
    }

    /// Returns and clears the events accumulated since the last call.
    pub fn take_events(&mut self) -> Vec<NetEvent> {
        std::mem::take(&mut self.events)
    }

    // ------------------------------------------------------------------
    // Client -> server packets
    // ------------------------------------------------------------------

    pub fn send_join(
        &mut self,
        team: u8,
        weapon: WeaponType,
        name: &str,
        kills: u32,
    ) -> CoreResult<()> {
        let color = self
            .world
            .as_ref()
            .ok_or_else(|| raise("Cannot join without a world"))?
            .world
            .get_team(team as i32)
            .color;
        self.queue_client_packet(outgoing::join(team, weapon, name, kills, color))
    }

    /// Sends the local player's current position.
    pub fn send_position(&mut self) -> CoreResult<()> {
        let position = self
            .local_player()
            .ok_or_else(|| raise("Cannot send a position without a local player"))?
            .position();
        self.queue_client_packet(outgoing::position(position))
    }

    pub fn send_orientation(&mut self, front: Vector3) -> CoreResult<()> {
        self.queue_client_packet(outgoing::orientation(front))
    }

    /// Sends the input bits, skipping the packet when nothing changed.
    pub fn send_player_input(&mut self, input: PlayerInput) -> CoreResult<()> {
        let player_id = self
            .local_player_id()
            .ok_or_else(|| raise("Cannot send input without a local player"))?;
        let bits = player_input_bits(input);
        if bits == self.last_player_input {
            return Ok(());
        }
        self.queue_client_packet(outgoing::player_input(player_id, input))?;
        self.last_player_input = bits;
        Ok(())
    }

    /// Sends the weapon input bits, skipping the packet when nothing changed.
    pub fn send_weapon_input(&mut self, input: WeaponInput) -> CoreResult<()> {
        let player_id = self
            .local_player_id()
            .ok_or_else(|| raise("Cannot send weapon input without a local player"))?;
        let bits = weapon_input_bits(input);
        if bits == self.last_weapon_input {
            return Ok(());
        }
        self.queue_client_packet(outgoing::weapon_input(player_id, input))?;
        self.last_weapon_input = bits;
        Ok(())
    }

    pub fn send_block_action(
        &mut self,
        position: IntVector3,
        action: BlockActionType,
    ) -> CoreResult<()> {
        let player_id = self
            .local_player_id()
            .ok_or_else(|| raise("Cannot send a block action without a local player"))?;
        self.queue_client_packet(outgoing::block_action(player_id, position, action))
    }

    pub fn send_block_line(
        &mut self,
        start: IntVector3,
        end: IntVector3,
    ) -> CoreResult<()> {
        let player_id = self
            .local_player_id()
            .ok_or_else(|| raise("Cannot send a block line without a local player"))?;
        self.queue_client_packet(outgoing::block_line(player_id, start, end))
    }

    pub fn send_reload(&mut self) -> CoreResult<()> {
        let player_id = self
            .local_player_id()
            .ok_or_else(|| raise("Cannot reload without a local player"))?;
        self.queue_client_packet(outgoing::weapon_reload(player_id))
    }

    /// Sends the local player's currently held block color.
    pub fn send_held_block_color(&mut self) -> CoreResult<()> {
        let player = self
            .local_player()
            .ok_or_else(|| raise("Cannot send a block color without a local player"))?;
        let packet = outgoing::held_block_color(player.id() as u8, player.block_color());
        self.queue_client_packet(packet)
    }

    /// Sends the local player's currently selected tool.
    pub fn send_tool(&mut self) -> CoreResult<()> {
        let player = self
            .local_player()
            .ok_or_else(|| raise("Cannot send a tool without a local player"))?;
        self.queue_client_packet(outgoing::tool(player.id() as u8, player.tool()))
    }

    pub fn send_grenade(&mut self, grenade: &Grenade) -> CoreResult<()> {
        let player_id = self
            .local_player_id()
            .ok_or_else(|| raise("Cannot send a grenade without a local player"))?;
        self.queue_client_packet(outgoing::grenade(
            player_id,
            grenade.fuse(),
            grenade.position(),
            grenade.velocity(),
        ))
    }

    pub fn send_hit(&mut self, target_player_id: u8, hit_type: HitType) -> CoreResult<()> {
        self.queue_client_packet(outgoing::hit(target_player_id, hit_type))
    }

    pub fn send_chat(&mut self, text: &str, global: bool) -> CoreResult<()> {
        let player_id = self
            .local_player_id()
            .ok_or_else(|| raise("Cannot send chat without a local player"))?;
        self.queue_client_packet(outgoing::chat(player_id, text, global))
    }

    pub fn send_weapon_change(&mut self, weapon: WeaponType) -> CoreResult<()> {
        let player_id = self
            .local_player_id()
            .ok_or_else(|| raise("Cannot change weapon without a local player"))?;
        self.queue_client_packet(outgoing::change_weapon(player_id, weapon))
    }

    pub fn send_team_change(&mut self, team: u8) -> CoreResult<()> {
        let player_id = self
            .local_player_id()
            .ok_or_else(|| raise("Cannot change team without a local player"))?;
        self.queue_client_packet(outgoing::change_team(player_id, team))
    }

    // ------------------------------------------------------------------
    // Internal: transport
    // ------------------------------------------------------------------

    fn now_ms(&self) -> u64 {
        self.clock_start.elapsed().as_millis() as u64
    }

    fn send_wire(&self, wire: &[u8]) -> CoreResult<()> {
        let socket = self.socket.as_ref().ok_or_else(|| raise("No UDP socket"))?;
        socket.send(wire)?;
        Ok(())
    }

    /// Flushes queued ENet commands and processes transport events.
    fn flush_transmit(&mut self) -> CoreResult<()> {
        let now = self.now_ms();
        let mut events = Vec::new();
        let mut wires = Vec::new();
        if let Some(enet) = self.enet.as_mut() {
            events = enet.drain_events();
            wires = enet.poll_transmit(now);
        }
        for wire in wires {
            self.send_wire(&wire)?;
        }
        self.process_enet_events(events)
    }

    fn process_enet_events(&mut self, events: Vec<EnetEvent>) -> CoreResult<()> {
        for event in events {
            match event {
                EnetEvent::Connected => {
                    if self.status == NetClientStatus::Connecting {
                        self.status_string = "Awaiting for state".to_owned();
                    }
                }
                EnetEvent::Packet { data, .. } => {
                    let responses = match self.handle_server_payload(&data) {
                        Ok(responses) => responses,
                        Err(error) => {
                            self.abort_with_error(&error);
                            self.events.push(NetEvent::Disconnected {
                                reason: error.to_string(),
                            });
                            return Err(error);
                        }
                    };
                    for response in responses {
                        self.queue_client_packet(response)?;
                    }
                }
                EnetEvent::Disconnected => {
                    let reason = "Unknown Reason".to_owned();
                    self.status = NetClientStatus::NotConnected;
                    self.status_string = format!("Disconnected: {reason}");
                    self.enet = None;
                    self.socket = None;
                    self.map_loader = None;
                    self.world = None;
                    self.saved_packets.clear();
                    self.events.push(NetEvent::Disconnected {
                        reason: reason.clone(),
                    });
                }
            }
        }
        Ok(())
    }

    fn abort_with_error(&mut self, error: &CoreError) {
        self.enet = None;
        self.socket = None;
        self.map_loader = None;
        self.world = None;
        self.saved_packets.clear();
        self.status = NetClientStatus::NotConnected;
        self.status_string = format!("Error: {}", error.message());
    }

    fn queue_client_packet(&mut self, packet: Vec<u8>) -> CoreResult<()> {
        let enet = self
            .enet
            .as_mut()
            .ok_or_else(|| raise("Not connected to a server"))?;
        if !enet.is_connected() {
            return Err(raise("Not connected to a server"));
        }
        enet.queue_reliable(0, &packet)
    }

    fn local_player(&self) -> Option<&Player> {
        self.world
            .as_ref()
            .and_then(|sync| sync.world.get_local_player())
    }

    // ------------------------------------------------------------------
    // Internal: server packets
    // ------------------------------------------------------------------

    /// Handles one ENet payload and returns the client packets to send back.
    ///
    /// Keeping responses in the return value makes the state machine testable
    /// with fabricated payloads and no server or socket.
    fn handle_server_payload(&mut self, data: &[u8]) -> CoreResult<Vec<Vec<u8>>> {
        let mut responses = Vec::new();
        if self.handle_handshake_packet(data, &mut responses)? {
            return Ok(responses);
        }

        match self.status {
            NetClientStatus::NotConnected => {}
            NetClientStatus::Connecting => {
                let packet = server::decode(data, self.protocol, self.max_slots())?;
                match packet {
                    ServerPacket::MapStart { size } => self.begin_map(size),
                    ServerPacket::Unknown(_) => {}
                    _ => {
                        return Err(raise(format!(
                            "Unexpected packet while connecting: {}",
                            data.first().copied().unwrap_or(0)
                        )));
                    }
                }
            }
            NetClientStatus::ReceivingMap => self.handle_map_packet(data)?,
            NetClientStatus::Connected => self.handle_game_packet(data)?,
        }

        Ok(responses)
    }

    fn handle_handshake_packet(
        &mut self,
        data: &[u8],
        responses: &mut Vec<Vec<u8>>,
    ) -> CoreResult<bool> {
        match data.first().copied() {
            Some(31) => {
                let packet = server::decode(data, self.protocol, self.max_slots())?;
                if let ServerPacket::HandshakeInit { challenge } = packet {
                    responses.push(outgoing::handshake_return(challenge));
                }
                Ok(true)
            }
            Some(33) => {
                // Both the simple and enhanced `VersionGet` variants are
                // answered with the simple `VersionSend` packet.
                responses.push(self.version_packet());
                Ok(true)
            }
            Some(60) => {
                let packet = server::decode(data, self.protocol, self.max_slots())?;
                if let ServerPacket::ExtensionInfo(offered) = packet {
                    self.negotiate_extensions(&offered);
                    let supported: Vec<(u8, u8)> = self
                        .extensions
                        .iter()
                        .map(|(&id, &version)| (id, version))
                        .collect();
                    responses.push(outgoing::extension_info(&supported));
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn version_packet(&self) -> Vec<u8> {
        let (major, minor, revision) = client_version();
        outgoing::version(major, minor, revision, CLIENT_VERSION_STRING)
    }

    fn negotiate_extensions(&mut self, offered: &[(u8, u8)]) {
        self.extensions.clear();
        for &(id, _server_version) in offered {
            if let Some(&(_, client_version)) = IMPLEMENTED_EXTENSIONS
                .iter()
                .find(|(known, _)| *known == id)
            {
                self.extensions.insert(id, client_version);
                if id == EXTENSION_128_PLAYER {
                    self.properties.many_players = true;
                }
            }
        }
    }

    fn max_slots(&self) -> usize {
        self.properties.max_num_player_slots()
    }

    // ------------------------------------------------------------------
    // Internal: map download
    // ------------------------------------------------------------------

    fn begin_map(&mut self, size: u32) {
        self.world = None;
        self.map_loader = Some(GameMapLoader::new());
        self.map_size = size;
        self.map_received = 0;
        self.saved_packets.clear();
        self.last_player_input = 0;
        self.last_weapon_input = 0;
        self.status = NetClientStatus::ReceivingMap;
        self.status_string = "Loading snapshot".to_owned();
    }

    fn handle_map_packet(&mut self, data: &[u8]) -> CoreResult<()> {
        match data.first().copied() {
            Some(18) => {
                // Restart map download if the server rotates again mid-transfer.
                let packet = server::decode(data, self.protocol, self.max_slots())?;
                if let ServerPacket::MapStart { size } = packet {
                    self.begin_map(size);
                }
            }
            Some(19) => {
                // MapChunk: everything after the type byte is compressed data.
                let bytes = &data[1..];
                let loader = self
                    .map_loader
                    .as_mut()
                    .ok_or_else(|| raise("Received a map chunk without a loader"))?;
                loader.add_raw_chunk(bytes)?;
                self.map_received = self.map_received.saturating_add(bytes.len() as u64);
            }
            Some(15) => {
                // The map transfer ends with a `StateData` packet.
                let packet = server::decode(data, self.protocol, self.max_slots())?;
                self.finish_map()?;
                self.apply_server_packet(packet)?;
            }
            Some(28) => {
                // A leftover reload from the previous round; pyspades does not
                // cancel it on map change, so drop it.
            }
            _ => self.saved_packets.push(data.to_vec()),
        }
        Ok(())
    }

    fn finish_map(&mut self) -> CoreResult<()> {
        let mut loader = self
            .map_loader
            .take()
            .ok_or_else(|| raise("The map has not been started"))?;
        loader.mark_eof();
        loader.wait_complete();
        let map = loader.take_game_map()?;

        let mut world = World::new(self.properties);
        world.set_map(Some(map));
        self.world = Some(WorldSync::new(world));
        self.status = NetClientStatus::Connected;
        self.status_string = NetClientStatus::Connected.as_str().to_owned();
        self.events.push(NetEvent::MapLoaded);

        let saved = std::mem::take(&mut self.saved_packets);
        for packet in saved {
            if let Err(error) = self.handle_game_packet(&packet) {
                self.saved_packets.clear();
                return Err(error);
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Internal: game packets
    // ------------------------------------------------------------------

    fn handle_game_packet(&mut self, data: &[u8]) -> CoreResult<()> {
        let packet = server::decode(data, self.protocol, self.max_slots())?;
        if let ServerPacket::MapStart { size } = packet {
            // Mid-session map rotation: drop the old world and stream the new map.
            self.begin_map(size);
            return Ok(());
        }
        self.apply_server_packet(packet)
    }

    fn apply_server_packet(&mut self, packet: ServerPacket) -> CoreResult<()> {
        match &packet {
            ServerPacket::Chat {
                player_id,
                chat_type,
                text,
            } => self.events.push(NetEvent::Chat {
                player_id: *player_id,
                chat_type: *chat_type,
                text: text.clone(),
            }),
            ServerPacket::KillAction {
                victim,
                killer,
                kill_type,
                respawn_time,
            } => self.events.push(NetEvent::Kill {
                victim: *victim,
                killer: *killer,
                kill_type: *kill_type,
                respawn_time: *respawn_time,
            }),
            ServerPacket::PlayerLeft { player_id } => {
                self.events.push(NetEvent::PlayerLeft {
                    player_id: *player_id,
                });
            }
            ServerPacket::IntelPickup { player_id } => {
                self.events.push(NetEvent::IntelPickup {
                    player_id: *player_id,
                });
            }
            ServerPacket::IntelDrop { player_id, .. } => {
                self.events.push(NetEvent::IntelDrop {
                    player_id: *player_id,
                });
            }
            ServerPacket::IntelCapture { player_id, winning } => {
                self.events.push(NetEvent::IntelCapture {
                    player_id: *player_id,
                    winning: *winning,
                });
            }
            ServerPacket::TerritoryCapture {
                territory_id,
                state,
                winning,
            } => {
                self.events.push(NetEvent::TerritoryCapture {
                    territory_id: *territory_id,
                    state: *state,
                    winning: *winning,
                });
            }
            _ => {}
        }

        if let Some(sync) = self.world.as_mut() {
            sync.apply(packet)?;
        }
        Ok(())
    }
}

impl Default for NetClient {
    fn default() -> Self {
        Self::new()
    }
}

fn player_input_bits(input: PlayerInput) -> u8 {
    let mut bits = 0u8;
    if input.move_forward {
        bits |= 1 << 0;
    }
    if input.move_backward {
        bits |= 1 << 1;
    }
    if input.move_left {
        bits |= 1 << 2;
    }
    if input.move_right {
        bits |= 1 << 3;
    }
    if input.jump {
        bits |= 1 << 4;
    }
    if input.crouch {
        bits |= 1 << 5;
    }
    if input.sneak {
        bits |= 1 << 6;
    }
    if input.sprint {
        bits |= 1 << 7;
    }
    bits
}

fn weapon_input_bits(input: WeaponInput) -> u8 {
    let mut bits = 0u8;
    if input.primary {
        bits |= 1 << 0;
    }
    if input.secondary {
        bits |= 1 << 1;
    }
    bits
}

const CLIENT_VERSION_STRING: &str = concat!("OpenSpades-RS ", env!("CARGO_PKG_VERSION"));

fn client_version() -> (u8, u8, u8) {
    let mut parts = env!("CARGO_PKG_VERSION").split('.');
    let mut next = || {
        parts
            .next()
            .and_then(|part| part.parse::<u8>().ok())
            .unwrap_or(0)
    };
    (next(), next(), next())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{PacketType, PacketWriter};
    use osp_client::GameMap;
    use osp_core::math::{IntVector3, Vector3};
    use osp_enet::protocol::{Command, Datagram};

    fn world() -> World {
        let mut world = World::new(GameProperties::new(ProtocolVersion::V075));
        world.set_map(Some(GameMap::new()));
        world
    }

    fn state_data_packet(player_id: u8) -> Vec<u8> {
        let mut w = PacketWriter::new(PacketType::StateData);
        w.u8(player_id)
            .color(IntVector3::make(1, 2, 3))
            .color(IntVector3::make(4, 5, 6))
            .color(IntVector3::make(7, 8, 9))
            .fixed_string("Blue", 10)
            .fixed_string("Green", 10)
            .u8(0) // CTF
            .u8(0)
            .u8(0) // scores
            .u8(10) // capture limit
            .u8(0) // no team carries the intel
            .vector3(Vector3::make(10.0, 11.0, 12.0))
            .vector3(Vector3::make(13.0, 14.0, 15.0))
            .vector3(Vector3::make(20.0, 21.0, 22.0))
            .vector3(Vector3::make(30.0, 31.0, 32.0));
        w.into_inner()
    }

    fn existing_player_packet(player_id: u8) -> Vec<u8> {
        let mut w = PacketWriter::new(PacketType::ExistingPlayer);
        w.u8(player_id)
            .u8(0)
            .u8(0)
            .u8(2) // weapon tool
            .u32(4)
            .color(IntVector3::make(10, 20, 30))
            .string("bob");
        w.into_inner()
    }

    /// A zlib stream using only stored (uncompressed) deflate blocks.
    fn zlib_stored(data: &[u8]) -> Vec<u8> {
        let mut out = vec![0x78, 0x01];
        if data.is_empty() {
            out.extend_from_slice(&[0x01, 0x00, 0x00, 0xff, 0xff]);
        } else {
            let mut position = 0usize;
            while position < data.len() {
                let length = (data.len() - position).min(65535);
                let last = position + length == data.len();
                out.push(if last { 1 } else { 0 });
                out.extend_from_slice(&(length as u16).to_le_bytes());
                out.extend_from_slice(&(!(length as u16)).to_le_bytes());
                out.extend_from_slice(&data[position..position + length]);
                position += length;
            }
        }

        let (mut a, mut b) = (1u32, 0u32);
        for &byte in data {
            a = (a + byte as u32) % 65521;
            b = (b + a) % 65521;
        }
        out.extend_from_slice(&((b << 16) | a).to_be_bytes());
        out
    }

    fn compressed_map() -> Vec<u8> {
        let mut map = GameMap::new();
        map.set(7, 9, 4, true, 0x00ff00, true);
        let mut raw = Vec::new();
        map.save(&mut raw).unwrap();
        zlib_stored(&raw)
    }

    #[test]
    fn handshake_packets_are_answered() {
        let mut client = NetClient::new();

        let mut w = PacketWriter::new(PacketType::MapCached);
        w.u32(0xdead_beef);
        let responses = client.handle_server_payload(&w.finish()).unwrap();
        assert_eq!(responses, vec![outgoing::handshake_return(0xdead_beef)]);

        let mut w = PacketWriter::new(PacketType::ExtensionInfo);
        w.u8(3)
            .u8(EXTENSION_128_PLAYER)
            .u8(1)
            .u8(193)
            .u8(1)
            .u8(60)
            .u8(2);
        let responses = client.handle_server_payload(&w.finish()).unwrap();
        assert_eq!(
            responses,
            vec![outgoing::extension_info(&[(EXTENSION_128_PLAYER, 1)])]
        );
        assert_eq!(client.extensions().get(&EXTENSION_128_PLAYER), Some(&1));
        assert!(client.properties().many_players);

        let w = PacketWriter::new(PacketType::VersionGet);
        let responses = client.handle_server_payload(&w.finish()).unwrap();
        assert_eq!(responses.len(), 1);
        assert_eq!(responses[0][0], PacketType::VersionSend as u8);
        assert_eq!(responses[0][1], b'o');
        assert_eq!(
            &responses[0][2..5],
            &[client_version().0, client_version().1, client_version().2]
        );
    }

    #[test]
    fn map_download_builds_the_world_and_replays_saved_packets() {
        let mut client = NetClient::new();
        client.status = NetClientStatus::Connecting;
        let compressed = compressed_map();

        let mut w = PacketWriter::new(PacketType::MapStart);
        w.u32(compressed.len() as u32);
        assert!(
            client
                .handle_server_payload(&w.finish())
                .unwrap()
                .is_empty()
        );
        assert_eq!(client.status(), NetClientStatus::ReceivingMap);
        assert_eq!(client.map_size(), compressed.len() as u32);

        // A player packet received during the download must be replayed once
        // the world exists.
        assert!(
            client
                .handle_server_payload(&existing_player_packet(5))
                .unwrap()
                .is_empty()
        );
        assert!(client.world().is_none());

        for chunk in compressed.chunks(37) {
            let mut w = PacketWriter::new(PacketType::MapChunk);
            w.bytes(chunk);
            client.handle_server_payload(&w.finish()).unwrap();
        }
        assert_eq!(client.map_received_bytes(), compressed.len() as u64);

        let responses = client.handle_server_payload(&state_data_packet(5)).unwrap();
        assert!(responses.is_empty());
        assert_eq!(client.status(), NetClientStatus::Connected);
        assert!(client.is_connected());

        let world = client.world().unwrap();
        assert!(world.map().unwrap().is_solid(7, 9, 4));
        assert_eq!(world.local_player_index(), Some(5));
        assert!(world.get_player(5).is_some());
        assert_eq!(world.player_persistent(5).unwrap().name, "bob");
        assert_eq!(client.local_player_id(), Some(5));

        let events = client.take_events();
        assert!(events.iter().any(|event| *event == NetEvent::MapLoaded));
        assert!(client.take_events().is_empty());
    }

    #[test]
    fn game_packets_update_the_world_and_emit_events() {
        let mut client = NetClient::new();
        client.world = Some(WorldSync::new(world()));
        client.status = NetClientStatus::Connected;

        let mut w = PacketWriter::new(PacketType::ChatMessage);
        w.u8(3).u8(0).string("gg").u8(0);
        client.handle_server_payload(&w.finish()).unwrap();

        let mut w = PacketWriter::new(PacketType::KillAction);
        w.u8(4).u8(5).u8(1).u8(20);
        client.handle_server_payload(&w.finish()).unwrap();

        assert_eq!(
            client.take_events(),
            vec![
                NetEvent::Chat {
                    player_id: 3,
                    chat_type: 0,
                    text: "gg".to_owned(),
                },
                NetEvent::Kill {
                    victim: 4,
                    killer: 5,
                    kill_type: 1,
                    respawn_time: 20,
                },
            ]
        );
    }

    #[test]
    fn block_action_is_applied_to_the_world() {
        let mut client = NetClient::new();
        client.world = Some(WorldSync::new(world()));
        client.status = NetClientStatus::Connected;

        let mut w = PacketWriter::new(PacketType::BlockAction);
        w.u8(0).u8(0).u32(10).u32(10).u32(5);
        client.handle_server_payload(&w.finish()).unwrap();
        client.world_mut().unwrap().advance(0.0).unwrap();
        assert!(client.world().unwrap().map().unwrap().is_solid(10, 10, 5));
    }

    #[test]
    fn transport_events_drive_the_status() {
        let mut client = NetClient::new();
        client.status = NetClientStatus::Connecting;

        client
            .process_enet_events(vec![EnetEvent::Connected])
            .unwrap();
        assert_eq!(client.status(), NetClientStatus::Connecting);
        assert_eq!(client.status_string(), "Awaiting for state");

        client
            .process_enet_events(vec![EnetEvent::Disconnected])
            .unwrap();
        assert_eq!(client.status(), NetClientStatus::NotConnected);
        assert_eq!(
            client.take_events(),
            vec![NetEvent::Disconnected {
                reason: "Unknown Reason".to_owned(),
            }]
        );

        // A disconnected client does not wait for or process anything.
        client.do_events(50).unwrap();
    }

    #[test]
    fn sends_fail_cleanly_without_a_connection() {
        let mut client = NetClient::new();
        assert!(client.send_chat("hi", true).is_err());
        assert!(client.send_position().is_err());
        assert!(client.send_reload().is_err());
        assert!(client.send_tool().is_err());
        assert!(client.map_receiving_progress().is_none());

        // A failed send must not poison the input deduplication state.
        client.world = Some(WorldSync::new(world()));
        client.world_mut().unwrap().set_local_player_index(Some(0));
        let input = PlayerInput {
            move_forward: true,
            ..PlayerInput::default()
        };
        assert!(client.send_player_input(input).is_err());
        assert_eq!(client.last_player_input, 0);
    }

    #[test]
    fn connect_sends_an_enet_connect_datagram() {
        let server = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        server
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let port = server.local_addr().unwrap().port();

        let mut client = NetClient::new();
        let address = ServerAddress::new(format!("127.0.0.1:{port}"), ProtocolVersion::V075);
        client.connect(&address).unwrap();
        assert_eq!(client.status(), NetClientStatus::Connecting);

        let mut buffer = [0u8; 2048];
        let (received, _) = server.recv_from(&mut buffer).unwrap();
        let datagram = Datagram::parse(&buffer[..received]).unwrap();
        match &datagram.commands[0].command {
            Command::Connect { connect, .. } => {
                assert_eq!(connect.channel_count, 1);
                // pyspades reads the protocol version from ENet's `data`.
                assert_eq!(connect.data, ProtocolVersion::V075 as u32);
                assert_ne!(connect.connect_id, 0);
            }
            other => panic!("expected CONNECT, got {other:?}"),
        }

        client.disconnect();
        assert_eq!(client.status(), NetClientStatus::NotConnected);
        assert!(client.world().is_none());
    }

    #[test]
    fn version_parsing_is_stable() {
        let (major, minor, revision) = client_version();
        assert!(major < 100 && minor < 100 && revision < 100);
        assert!(CLIENT_VERSION_STRING.contains("OpenSpades-RS"));
    }

    #[test]
    fn mid_session_map_start_restarts_map_download() {
        let mut client = NetClient::new();
        client.status = NetClientStatus::Connected;
        client.world = Some(WorldSync::new(world()));
        client.last_player_input = 0b0101;
        client.last_weapon_input = 0b0010;
        assert_eq!(client.status(), NetClientStatus::Connected);
        assert!(client.world().is_some());

        let mut start = PacketWriter::new(PacketType::MapStart);
        start.u32(1234);
        client.handle_server_payload(&start.finish()).unwrap();

        assert_eq!(client.status(), NetClientStatus::ReceivingMap);
        assert!(client.world().is_none());
        assert_eq!(client.map_size(), 1234);
        assert_eq!(client.last_player_input, 0);
        assert_eq!(client.last_weapon_input, 0);
    }

    #[test]
    fn objective_packets_emit_net_events() {
        let mut client = NetClient::new();
        client.status = NetClientStatus::Connected;
        client.world = Some(WorldSync::new(world()));

        let mut pickup = PacketWriter::new(PacketType::IntelPickup);
        pickup.u8(3);
        client.handle_server_payload(&pickup.finish()).unwrap();

        let mut drop = PacketWriter::new(PacketType::IntelDrop);
        drop.u8(3).f32(10.0).f32(20.0).f32(30.0);
        client.handle_server_payload(&drop.finish()).unwrap();

        let mut capture = PacketWriter::new(PacketType::IntelCapture);
        capture.u8(4).u8(1);
        client.handle_server_payload(&capture.finish()).unwrap();

        let mut territory = PacketWriter::new(PacketType::TerritoryCapture);
        territory.u8(2).u8(1).u8(0);
        client.handle_server_payload(&territory.finish()).unwrap();

        assert_eq!(
            client.take_events(),
            vec![
                NetEvent::IntelPickup { player_id: 3 },
                NetEvent::IntelDrop { player_id: 3 },
                NetEvent::IntelCapture {
                    player_id: 4,
                    winning: true,
                },
                NetEvent::TerritoryCapture {
                    territory_id: 2,
                    state: 0,
                    winning: true,
                },
            ]
        );
    }
}
