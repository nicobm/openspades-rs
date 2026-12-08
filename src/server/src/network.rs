//! Networked Ace of Spades 0.75 server.
//!
//! [`NetworkServer`] puts the authoritative [`LocalServer`] behind an ENet/UDP
//! transport ([`osp_enet::server::EnetServer`]). It implements the piqueserver
//! handshake (HandShakeInit / VersionGet / ExtensionInfo), streams the map
//! (VOXLAP5 + zlib, `MapStart` / `MapChunk`), keeps each peer's session, applies
//! client packets to the authoritative world and broadcasts the per-tick
//! snapshots.
//!
//! The in-process [`crate::LocalMatch`] path is untouched; this module is an
//! additional front end for real sockets.

use std::collections::BTreeMap;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use osp_client::physics::WeaponType;
use osp_client::{GameMap, GameModeType};
use osp_core::error::{CoreError, CoreResult};
use osp_core::server_address::ProtocolVersion;
use osp_enet::server::{EnetServer, ServerEvent};
use osp_net::encode_server_packet;
use osp_net::protocol::PacketType;
use osp_net::server::{self, ServerPacket};

use crate::LocalServer;

/// Protocol extension implemented/offered by this server: 192 is the
/// 128-player extension, 193 the chat-type extension piqueserver asks for.
const SERVER_EXTENSIONS: &[(u8, u8)] = &[(192, 1), (193, 1)];

/// Maximum number of simultaneous ENet peers.
const MAX_PEERS: usize = 32;

/// Map transfer chunk size used by piqueserver.
const MAP_CHUNK_SIZE: usize = 8192;

/// Server tick period in milliseconds.
const TICK_MS: u64 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SessionStage {
    Handshaking,
    DownloadingMap,
    Joined,
}

struct PeerSession {
    player_id: i32,
    stage: SessionStage,
    team: u8,
}

/// Snapshot of the server state, suitable for a UI or a status command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerStatus {
    pub peers: usize,
    pub joined: usize,
    pub players: usize,
    pub bots: usize,
    pub tick: u64,
    pub mode: GameModeType,
}

/// A standalone ENet/UDP server wrapping [`LocalServer`].
pub struct NetworkServer {
    enet: EnetServer,
    local: LocalServer,
    mode: GameModeType,
    bot_count: usize,
    map_data: Vec<u8>,
    sessions: BTreeMap<u16, PeerSession>,
    player_to_peer: BTreeMap<i32, u16>,
    started: Instant,
    last_tick_ms: u64,
    tick: u64,
    running: Arc<AtomicBool>,
}

impl NetworkServer {
    /// Binds a server with the procedural map, spawns `bot_count` bots and
    /// prepares the compressed map download.
    pub fn bind(
        addr: impl ToSocketAddrs,
        mode: GameModeType,
        bot_count: usize,
    ) -> CoreResult<Self> {
        Self::bind_with_map(addr, GameMap::procedural_small(), mode, bot_count)
    }

    /// Binds a server on an explicit map (tests use `GameMap::new()` for a
    /// small, fast map).
    pub fn bind_with_map(
        addr: impl ToSocketAddrs,
        map: GameMap,
        mode: GameModeType,
        bot_count: usize,
    ) -> CoreResult<Self> {
        let mut local = LocalServer::new_with_mode(map, mode);
        local.spawn_default_bots(bot_count)?;

        let mut raw = Vec::new();
        local
            .world()
            .map()
            .ok_or_else(|| CoreError::new("RuntimeError", "server has no map"))?
            .save(&mut raw)?;
        let map_data = osp_core::deflate::compress(&raw)?;

        let enet = EnetServer::bind(addr, MAX_PEERS)?;
        Ok(Self {
            enet,
            local,
            mode,
            bot_count,
            map_data,
            sessions: BTreeMap::new(),
            player_to_peer: BTreeMap::new(),
            started: Instant::now(),
            last_tick_ms: 0,
            tick: 0,
            running: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn local_addr(&self) -> CoreResult<SocketAddr> {
        self.enet.local_addr()
    }

    pub fn local_server(&self) -> &LocalServer {
        &self.local
    }

    pub fn local_server_mut(&mut self) -> &mut LocalServer {
        &mut self.local
    }

    pub fn status(&self) -> ServerStatus {
        let joined = self
            .sessions
            .values()
            .filter(|session| session.stage == SessionStage::Joined)
            .count();
        ServerStatus {
            peers: self.enet.peer_count(),
            joined,
            players: self.local.world().num_players(),
            bots: self.bot_count.max(self.local.num_bots()),
            tick: self.tick,
            mode: self.mode,
        }
    }

    pub fn peer_count(&self) -> usize {
        self.enet.peer_count()
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// Requests [`NetworkServer::run_forever`] / [`NetworkServer::run_for`] to
    /// stop. Safe to call from another thread.
    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
    }

    /// One server iteration: receive and dispatch datagrams, advance the
    /// authoritative world when a tick is due, broadcast snapshots and flush
    /// queued datagrams.
    pub fn step(&mut self) -> CoreResult<()> {
        let now = self.now_ms();
        let events = self.enet.service(now)?;
        for event in events {
            self.handle_event(event)?;
        }

        let elapsed = now.saturating_sub(self.last_tick_ms);
        if elapsed >= TICK_MS {
            let dt = (elapsed as f32 / 1000.0).clamp(0.001, 0.25);
            self.last_tick_ms = now;
            self.tick = self.tick.wrapping_add(1);
            self.local.advance(dt)?;
            self.broadcast_snapshot()?;
        }

        self.enet.flush(now)?;
        Ok(())
    }

    /// Runs the 16 ms server loop until [`NetworkServer::stop`] is called.
    pub fn run_forever(&mut self) {
        self.running.store(true, Ordering::SeqCst);
        while self.running.load(Ordering::SeqCst) {
            if let Err(error) = self.step() {
                eprintln!("[server] step failed: {error}");
            }
            std::thread::sleep(Duration::from_millis(TICK_MS));
        }
    }

    /// Runs the loop for at most `duration` (used by tests and the CLI's
    /// bounded modes).
    pub fn run_for(&mut self, duration: Duration) {
        self.running.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + duration;
        while self.running.load(Ordering::SeqCst) && Instant::now() < deadline {
            if let Err(error) = self.step() {
                eprintln!("[server] step failed: {error}");
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        self.running.store(false, Ordering::SeqCst);
    }

    fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    // ------------------------------------------------------------------
    // ENet events
    // ------------------------------------------------------------------

    fn handle_event(&mut self, event: ServerEvent) -> CoreResult<()> {
        match event {
            ServerEvent::Connected { peer, addr } => {
                let player_id = match self.local.reserve_player_id() {
                    Ok(player_id) => player_id,
                    Err(error) => {
                        eprintln!("[server] cannot accept peer {peer} from {addr}: {error}");
                        self.enet.disconnect(peer);
                        return Ok(());
                    }
                };
                self.sessions.insert(
                    peer,
                    PeerSession {
                        player_id,
                        stage: SessionStage::Handshaking,
                        team: 0,
                    },
                );
                eprintln!("[server] peer {peer} connected from {addr} (slot {player_id})");
                if let Err(error) = self.send_handshake_and_map(peer, player_id) {
                    eprintln!("[server] failed to start session for peer {peer}: {error}");
                    self.enet.disconnect(peer);
                } else if let Some(session) = self.sessions.get_mut(&peer) {
                    session.stage = SessionStage::DownloadingMap;
                }
            }
            ServerEvent::Disconnected { peer } => {
                let Some(session) = self.sessions.remove(&peer) else {
                    return Ok(());
                };
                self.player_to_peer.remove(&session.player_id);
                if session.stage == SessionStage::Joined {
                    eprintln!("[server] peer {peer} (slot {}) left", session.player_id);
                    let _ = self.local.disconnect_player(session.player_id);
                    self.broadcast_snapshot()?;
                } else {
                    self.local.release_player_id(session.player_id);
                    eprintln!("[server] peer {peer} disconnected before joining");
                }
            }
            ServerEvent::Receive { peer, data, .. } => {
                if let Err(error) = self.handle_client_payload(peer, &data) {
                    // A malformed or unsupported packet must not kill the
                    // session; report it and keep going.
                    eprintln!("[server] peer {peer} packet ignored: {error}");
                }
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Handshake and map transfer
    // ------------------------------------------------------------------

    fn send_handshake_and_map(&mut self, peer: u16, player_id: i32) -> CoreResult<()> {
        for packet in [
            ServerPacket::HandshakeInit { challenge: 42 },
            ServerPacket::VersionGet {
                properties: Vec::new(),
            },
            ServerPacket::ExtensionInfo(SERVER_EXTENSIONS.to_vec()),
        ] {
            self.send_reliable(peer, &packet)?;
        }

        self.send_reliable(
            peer,
            &ServerPacket::MapStart {
                size: self.map_data.len() as u32,
            },
        )?;
        let map_size = self.map_data.len();
        let mut offset = 0usize;
        while offset < map_size {
            let end = (offset + MAP_CHUNK_SIZE).min(map_size);
            let chunk = self.map_data[offset..end].to_vec();
            self.send_reliable(peer, &ServerPacket::MapChunk(chunk))?;
            offset = end;
        }
        for packet in self.local.initial_packets_for(player_id as u8) {
            self.send_reliable(peer, &packet)?;
        }
        Ok(())
    }

    fn send_reliable(&mut self, peer: u16, packet: &ServerPacket) -> CoreResult<()> {
        let bytes = encode_server_packet(packet, ProtocolVersion::V075);
        self.enet.queue_reliable(peer, 0, &bytes)
    }

    fn send_unreliable(&mut self, peer: u16, packet: &ServerPacket) -> CoreResult<()> {
        let bytes = encode_server_packet(packet, ProtocolVersion::V075);
        self.enet.queue_unreliable(peer, 0, &bytes)
    }

    fn joined_peers(&self) -> Vec<(u16, i32, u8)> {
        self.sessions
            .iter()
            .filter(|(_, session)| session.stage == SessionStage::Joined)
            .map(|(&peer, session)| (peer, session.player_id, session.team))
            .collect()
    }

    fn broadcast_reliable(&mut self, packet: &ServerPacket) -> CoreResult<()> {
        for (peer, _, _) in self.joined_peers() {
            if let Err(error) = self.send_reliable(peer, packet) {
                eprintln!("[server] failed to send packet to peer {peer}: {error}");
            }
        }
        Ok(())
    }

    fn broadcast_to_all_but(&mut self, packet: &ServerPacket, except: u16) -> CoreResult<()> {
        for (peer, _, _) in self.joined_peers() {
            if peer == except {
                continue;
            }
            if let Err(error) = self.send_reliable(peer, packet) {
                eprintln!("[server] failed to send packet to peer {peer}: {error}");
            }
        }
        Ok(())
    }

    fn broadcast_unreliable(&mut self, packet: &ServerPacket) -> CoreResult<()> {
        for (peer, _, _) in self.joined_peers() {
            if let Err(error) = self.send_unreliable(peer, packet) {
                eprintln!("[server] failed to send packet to peer {peer}: {error}");
            }
        }
        Ok(())
    }

    fn broadcast_chat(&mut self, chat: &ServerPacket) -> CoreResult<()> {
        let (sender_team, global) = match chat {
            ServerPacket::Chat {
                player_id,
                chat_type,
                ..
            } => (
                self.local
                    .world()
                    .get_player(*player_id as usize)
                    .map(|player| player.team_id() as u8)
                    .unwrap_or(0),
                *chat_type == 0,
            ),
            _ => (0, true),
        };
        for (peer, _, team) in self.joined_peers() {
            if !global && team != sender_team {
                continue;
            }
            if let Err(error) = self.send_reliable(peer, chat) {
                eprintln!("[server] failed to send chat to peer {peer}: {error}");
            }
        }
        Ok(())
    }

    fn broadcast_snapshot(&mut self) -> CoreResult<()> {
        let packets = self.local.snapshot();
        for packet in packets {
            match packet {
                ServerPacket::WorldUpdate(_) => self.broadcast_unreliable(&packet)?,
                ServerPacket::StateData(state) => {
                    // `StateData` carries the recipient's local player ID, so
                    // encode it once per peer instead of broadcasting one.
                    for (peer, player_id, _) in self.joined_peers() {
                        let mut state = state.clone();
                        state.player_id = player_id as u8;
                        if let Err(error) =
                            self.send_reliable(peer, &ServerPacket::StateData(state))
                        {
                            eprintln!("[server] failed to send StateData to peer {peer}: {error}");
                        }
                    }
                }
                ServerPacket::Chat { .. } => self.broadcast_chat(&packet)?,
                other => self.broadcast_reliable(&other)?,
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Client packets
    // ------------------------------------------------------------------

    fn handle_client_payload(&mut self, peer: u16, data: &[u8]) -> CoreResult<()> {
        let Some(&kind) = data.first() else {
            return Ok(());
        };
        let Some(session) = self.sessions.get(&peer) else {
            return Ok(());
        };
        let player_id = session.player_id;
        let joined = session.stage == SessionStage::Joined;

        if kind == PacketType::ExistingPlayer as u8 {
            if joined {
                return Ok(());
            }
            return self.handle_join(peer, data);
        }
        if !joined {
            return Ok(());
        }

        // Hit is the one client packet whose type byte collides with a
        // server packet (`SetHp`), so decode it directly.
        if kind == PacketType::HitPacket as u8 {
            if data.len() < 3 {
                return Err(CoreError::new("RuntimeError", "truncated hit packet"));
            }
            let target = data[1] as i32;
            let wire_hit_type = data[2];
            let outcome = self.local.apply_hit(player_id, target, wire_hit_type)?;
            return self.dispatch_outcome(peer, player_id, outcome);
        }

        let packet = match server::decode(data, ProtocolVersion::V075, 128) {
            Ok(packet) => packet,
            Err(error) => {
                eprintln!("[server] peer {peer} sent an undecodable packet: {error}");
                return Ok(());
            }
        };

        match &packet {
            ServerPacket::Position(_)
            | ServerPacket::Orientation(_)
            | ServerPacket::Input { .. }
            | ServerPacket::WeaponInput { .. }
            | ServerPacket::BlockAction { .. }
            | ServerPacket::BlockLine { .. }
            | ServerPacket::Chat { .. }
            | ServerPacket::Grenade { .. }
            | ServerPacket::SetTool { .. }
            | ServerPacket::SetColour { .. }
            | ServerPacket::WeaponReload { .. }
            | ServerPacket::ChangeTeam { .. }
            | ServerPacket::ChangeWeapon { .. } => {
                let outcome = self.local.apply_client_packet(player_id, &packet)?;
                self.dispatch_outcome(peer, player_id, outcome)
            }
            other => {
                eprintln!(
                    "[server] peer {peer} sent an unsupported packet type {} ({other:?})",
                    kind
                );
                Ok(())
            }
        }
    }

    fn handle_join(&mut self, peer: u16, data: &[u8]) -> CoreResult<()> {
        let Some(session) = self.sessions.get(&peer) else {
            return Ok(());
        };
        let player_id = session.player_id;

        if self.local.world().get_player(player_id as usize).is_some() {
            return Ok(());
        }

        let packet = server::decode(data, ProtocolVersion::V075, 128)?;
        let ServerPacket::ExistingPlayer {
            team,
            weapon,
            kills,
            color,
            name,
            ..
        } = packet
        else {
            return Ok(());
        };

        let team = team.min(1) as i32;
        let weapon = weapon_from_byte(weapon)?;
        let name = sanitize_name(&name);
        self.local
            .spawn_player_with_id(player_id, team, weapon, &name)?;

        if let Some(persistent) = self
            .local
            .world_mut()
            .player_persistent_mut(player_id as usize)
        {
            persistent.kills = kills as i32;
        }
        self.local
            .world_mut()
            .with_player_mut(player_id as usize, |player, _| {
                player.set_held_block_color(color);
            });

        // Mark the session joined before broadcasting so the joiner receives
        // its own CreatePlayer (the client needs the world object to appear).
        if let Some(session) = self.sessions.get_mut(&peer) {
            session.stage = SessionStage::Joined;
            session.team = team as u8;
        }
        self.player_to_peer.insert(player_id, peer);

        // Refresh the score/mode state (it may have changed while the client
        // was downloading the map) and describe every already-spawned player
        // to the joiner (piqueserver replays these as saved ExistingPlayer
        // packets after the map).
        self.send_reliable(peer, &self.local.state_data_packet(player_id as u8))?;
        let existed: Vec<u8> = (0..self.local.world().num_player_slots())
            .filter(|&index| {
                index != player_id as usize && self.local.world().get_player(index).is_some()
            })
            .map(|index| index as u8)
            .collect();
        for index in existed {
            if let Some(packet) = self.local.existing_player_packet(index) {
                self.send_reliable(peer, &packet)?;
            }
        }

        let player = self
            .local
            .world()
            .get_player(player_id as usize)
            .ok_or_else(|| CoreError::new("RuntimeError", "joined player vanished"))?;
        let create = ServerPacket::CreatePlayer {
            player_id: player_id as u8,
            weapon: player.weapon_type() as u8,
            team: player.team_id().clamp(0, 1) as u8,
            position: player.position(),
            name: name.clone(),
        };
        self.broadcast_reliable(&create)?;

        // The joiner and everyone else get a fresh transform snapshot.
        self.broadcast_snapshot()?;

        eprintln!(
            "[server] peer {peer} joined as slot {player_id} (team {team}, weapon {} name {name:?})",
            weapon as u8
        );
        Ok(())
    }

    fn dispatch_outcome(
        &mut self,
        peer: u16,
        player_id: i32,
        outcome: crate::ClientPacketOutcome,
    ) -> CoreResult<()> {
        let _ = player_id;
        for packet in outcome.broadcasts {
            if matches!(packet, ServerPacket::Chat { .. }) {
                self.broadcast_chat(&packet)?;
            } else {
                self.broadcast_reliable(&packet)?;
            }
        }
        for packet in outcome.broadcasts_except_sender {
            self.broadcast_to_all_but(&packet, peer)?;
        }
        for (target, packet) in outcome.targeted {
            if let Some(&target_peer) = self.player_to_peer.get(&(target as i32)) {
                if let Err(error) = self.send_reliable(target_peer, &packet) {
                    eprintln!(
                        "[server] failed to send targeted packet to peer {target_peer}: {error}"
                    );
                }
            }
        }
        Ok(())
    }
}

fn weapon_from_byte(byte: u8) -> CoreResult<WeaponType> {
    Ok(match byte {
        0 => WeaponType::Rifle,
        1 => WeaponType::Smg,
        2 => WeaponType::Shotgun,
        other => {
            return Err(CoreError::new(
                "RuntimeError",
                format!("invalid weapon {other}"),
            ));
        }
    })
}

fn sanitize_name(name: &str) -> String {
    let name: String = name.chars().filter(|&ch| ch != '\0').take(16).collect();
    if name.trim().is_empty() {
        "Player".to_owned()
    } else {
        name
    }
}
