//! Game session: the in-process local match or a remote Ace of Spades server.
//!
//! [`GameSession`] is the single game backend the application talks to. The
//! [`Local`](GameSession::Local) variant wraps [`osp_server::LocalMatch`] and
//! keeps the original offline behaviour untouched. The
//! [`Remote`](GameSession::Remote) variant wraps [`NetClient`]: it pumps ENet,
//! predicts the local player against the downloaded map and forwards player
//! input/actions to the server. Both expose the same read-only surface the app
//! already uses for the HUD, camera, scoreboard and effects.

use std::time::Instant;

use osp_client::physics::{BlockActionType, HitType, WeaponType};
use osp_client::{GameProperties, Grenade, Player, PlayerInput, ToolType, WeaponInput, World};
use osp_core::error::{CoreError, CoreResult};
use osp_core::math::{IntVector3, Vector3};
use osp_core::server_address::{ProtocolVersion, ServerAddress};
use osp_net::{NetClient, NetClientStatus, NetEvent};
use osp_server::LocalMatch;

/// Position/orientation send period, in seconds. 20 Hz keeps the server fed
/// without flooding it (the original client sends on its own 60 Hz timer).
const POSITION_SEND_INTERVAL: f32 = 0.05;
/// Seconds to wait for the ENet handshake before reporting a timeout.
const CONNECT_TIMEOUT: f32 = 10.0;
/// Client display name used when joining a server with default options.
const DEFAULT_PLAYER_NAME: &str = "Player";

/// Team, weapon and display name requested when joining a remote server.
///
/// [`Default`] reproduces the historical join behaviour (team 0, rifle,
/// "Player"); the app overrides it with the startup menu selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinOptions {
    /// Requested team index (0 = Green, 1 = Red in the startup menu).
    pub team: u8,
    pub weapon: WeaponType,
    pub name: String,
}

impl Default for JoinOptions {
    fn default() -> Self {
        Self {
            team: 0,
            weapon: WeaponType::Rifle,
            name: DEFAULT_PLAYER_NAME.to_owned(),
        }
    }
}

/// High-level state of a [`GameSession`], used to drive the loading screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionPhase {
    /// The offline local match; gameplay is always available.
    Local,
    /// The ENet handshake is in progress.
    Connecting,
    /// The map download is in progress.
    ReceivingMap,
    /// The map is loaded and the join packet was sent; waiting for the local
    /// player to be created by the server.
    Joining,
    /// A live match (local or remote).
    Playing,
    /// The remote connection failed or was lost.
    Failed,
}

impl SessionPhase {
    /// Whether the HUD/gameplay loop should run.
    pub const fn is_playing(self) -> bool {
        matches!(self, Self::Local | Self::Playing)
    }
}

fn raise(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

/// The application's game backend.
pub enum GameSession {
    Local(LocalMatch),
    Remote(RemoteMatch),
}

impl GameSession {
    pub fn local(match_: LocalMatch) -> Self {
        Self::Local(match_)
    }

    /// Parses `text` and starts connecting with an explicit team, weapon and
    /// display name. A malformed address is reported synchronously;
    /// connection failures surface later through [`GameSession::error`].
    ///
    /// [`JoinOptions::default`] keeps the historical join (team 0, rifle,
    /// "Player").
    pub fn connect_with_options(text: &str, options: JoinOptions) -> Result<Self, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("Enter an aos:// server address".to_owned());
        }
        let address = ServerAddress::new(text, ProtocolVersion::V075);
        if !address.valid() {
            return Err("Enter an aos:// server address".to_owned());
        }
        Ok(Self::Remote(RemoteMatch::connect(address, options)))
    }

    pub fn is_remote(&self) -> bool {
        matches!(self, Self::Remote(_))
    }

    pub fn client_world(&self) -> &World {
        match self {
            Self::Local(match_) => match_.client_world(),
            Self::Remote(remote) => remote.client_world(),
        }
    }

    pub fn client_world_mut(&mut self) -> &mut World {
        match self {
            Self::Local(match_) => match_.client_world_mut(),
            Self::Remote(remote) => remote.client_world_mut(),
        }
    }

    pub fn local_player(&self) -> Option<&Player> {
        match self {
            Self::Local(match_) => match_.local_player(),
            Self::Remote(remote) => remote.client_world().get_local_player(),
        }
    }

    pub fn local_player_id(&self) -> i32 {
        match self {
            Self::Local(match_) => match_.local_player_id(),
            Self::Remote(remote) => remote.local_player_id(),
        }
    }

    /// Render transform for a remote player, interpolated between the last two
    /// snapshots. Returns `None` for the local player (prediction) and for
    /// slots with no remote transform yet; callers fall back to the
    /// authoritative `Player` transform.
    pub fn render_transform(&self, player_id: usize) -> Option<(Vector3, Vector3)> {
        match self {
            Self::Local(_) => None,
            Self::Remote(remote) => remote
                .client
                .world_sync()
                .and_then(|sync| sync.interpolated_transform(player_id, Instant::now())),
        }
    }

    pub fn local_eye(&self) -> Option<Vector3> {
        self.local_player().map(|player| player.eye())
    }

    pub fn local_front(&self) -> Option<Vector3> {
        self.local_player().map(|player| player.front())
    }

    pub fn local_health(&self) -> Option<i32> {
        self.local_player().map(|player| player.health())
    }

    pub fn local_ammo(&self) -> Option<(i32, i32)> {
        self.local_player()
            .map(|player| (player.weapon().get_ammo(), player.weapon().get_stock()))
    }

    pub fn local_blocks(&self) -> Option<i32> {
        self.local_player().map(|player| player.num_blocks())
    }

    pub fn local_grenades(&self) -> Option<i32> {
        self.local_player().map(|player| player.num_grenades())
    }

    pub fn local_tool(&self) -> Option<ToolType> {
        self.local_player().map(|player| player.tool())
    }

    pub fn set_input(&mut self, input: PlayerInput, weapon_input: WeaponInput) -> CoreResult<()> {
        match self {
            Self::Local(match_) => match_.set_input(input, weapon_input),
            Self::Remote(remote) => {
                remote.set_input(input, weapon_input);
                Ok(())
            }
        }
    }

    pub fn set_tool(&mut self, tool: ToolType) -> CoreResult<()> {
        match self {
            Self::Local(match_) => match_.set_tool(tool),
            Self::Remote(remote) => remote.set_tool(tool),
        }
    }

    pub fn reload(&mut self) -> CoreResult<()> {
        match self {
            Self::Local(match_) => match_.reload(),
            Self::Remote(remote) => remote.reload(),
        }
    }

    /// Sets the block color for the next placement (local server or remote
    /// client plus a `SetColour` packet).
    pub fn set_block_color(&mut self, color: osp_core::math::IntVector3) -> CoreResult<()> {
        match self {
            Self::Local(match_) => {
                match_.set_block_color(color);
                Ok(())
            }
            Self::Remote(remote) => remote.set_block_color(color),
        }
    }

    pub fn advance(&mut self, dt: f32) -> CoreResult<()> {
        match self {
            Self::Local(match_) => match_.advance(dt),
            Self::Remote(remote) => remote.advance(dt),
        }
    }

    /// Turns the local player (mouse look). The local match turns the
    /// authoritative player; the remote session predicts the turn locally and
    /// sends the orientation with the next position update.
    pub fn turn(&mut self, longitude: f32, latitude: f32) {
        match self {
            Self::Local(match_) => {
                let index = match_.local_player_id() as usize;
                let _ = match_
                    .server_mut()
                    .world_mut()
                    .with_player_mut(index, |player, _world| {
                        player.turn(longitude, latitude);
                    });
            }
            Self::Remote(remote) => remote.turn(longitude, latitude),
        }
    }

    pub fn send_chat(&mut self, text: &str, global: bool) -> CoreResult<()> {
        match self {
            Self::Local(_) => Ok(()),
            Self::Remote(remote) => remote.send_chat(text, global),
        }
    }

    /// Routes a block action to the server. The local match does its own
    /// simulation, so this is a no-op there.
    pub fn send_block_action(
        &mut self,
        position: IntVector3,
        action: BlockActionType,
    ) -> CoreResult<()> {
        match self {
            Self::Local(_) => Ok(()),
            Self::Remote(remote) => remote.send_block_action(position, action),
        }
    }

    /// Routes a drawn block line to the server.
    pub fn send_block_line(&mut self, start: IntVector3, end: IntVector3) -> CoreResult<()> {
        match self {
            Self::Local(_) => Ok(()),
            Self::Remote(remote) => remote.send_block_line(start, end),
        }
    }

    /// Routes a thrown grenade to the server.
    pub fn send_grenade(&mut self, grenade: &Grenade) -> CoreResult<()> {
        match self {
            Self::Local(_) => Ok(()),
            Self::Remote(remote) => remote.send_grenade(grenade),
        }
    }

    /// Reports a client-detected hit to the server.
    pub fn send_hit(&mut self, target: u8, hit_type: HitType) -> CoreResult<()> {
        match self {
            Self::Local(_) => Ok(()),
            Self::Remote(remote) => remote.send_hit(target, hit_type),
        }
    }

    /// Drops a remote connection. The local match has nothing to drop.
    pub fn disconnect(&mut self) {
        if let Self::Remote(remote) = self {
            remote.disconnect();
        }
    }

    pub fn phase(&self) -> SessionPhase {
        match self {
            Self::Local(_) => SessionPhase::Local,
            Self::Remote(remote) => remote.phase(),
        }
    }

    /// Bumped whenever a newly downloaded remote map becomes available, so the
    /// app can rebuild its renderer.
    pub fn map_generation(&self) -> u64 {
        match self {
            Self::Local(_) => 0,
            Self::Remote(remote) => remote.map_generation(),
        }
    }

    pub fn status_string(&self) -> Option<&str> {
        match self {
            Self::Local(_) => None,
            Self::Remote(remote) => Some(remote.status_string()),
        }
    }

    pub fn map_progress(&self) -> Option<f32> {
        match self {
            Self::Local(_) => None,
            Self::Remote(remote) => remote.map_progress(),
        }
    }

    pub fn map_size(&self) -> u32 {
        match self {
            Self::Local(_) => 0,
            Self::Remote(remote) => remote.map_size(),
        }
    }

    pub fn map_received_bytes(&self) -> u64 {
        match self {
            Self::Local(_) => 0,
            Self::Remote(remote) => remote.map_received_bytes(),
        }
    }

    pub fn error(&self) -> Option<&str> {
        match self {
            Self::Local(_) => None,
            Self::Remote(remote) => remote.error(),
        }
    }

    /// Drains notifications (chat/kills/player leaves) produced by the remote
    /// server. The local match emits through its world listener instead.
    pub fn take_events(&mut self) -> Vec<NetEvent> {
        match self {
            Self::Local(_) => Vec::new(),
            Self::Remote(remote) => remote.take_events(),
        }
    }
}

/// A remote match over ENet.
pub struct RemoteMatch {
    client: NetClient,
    /// Team, weapon and name sent in the join packet.
    join_options: JoinOptions,
    /// World handed to the app before the real map arrives, so every accessor
    /// stays infallible while connecting.
    fallback_world: World,
    pending_input: PlayerInput,
    pending_weapon_input: WeaponInput,
    join_sent: bool,
    send_clock: f32,
    /// Seconds spent in `Connecting`; the ENet handshake is abandoned after
    /// [`CONNECT_TIMEOUT`] so a wrong address cannot hang the loading screen.
    connect_elapsed: f32,
    map_generation: u64,
    map_loaded: bool,
    error: Option<String>,
    events: Vec<NetEvent>,
}

impl RemoteMatch {
    fn connect(address: ServerAddress, join_options: JoinOptions) -> Self {
        let mut client = NetClient::new();
        let error = client.connect(&address).err().map(|err| err.to_string());
        Self {
            client,
            join_options,
            fallback_world: World::new(GameProperties::new(ProtocolVersion::V075)),
            pending_input: PlayerInput::default(),
            pending_weapon_input: WeaponInput::default(),
            join_sent: false,
            send_clock: 0.0,
            connect_elapsed: 0.0,
            map_generation: 0,
            map_loaded: false,
            error,
            events: Vec::new(),
        }
    }

    /// Team, weapon and name requested by this session's join packet.
    #[cfg(test)]
    fn join_options(&self) -> &JoinOptions {
        &self.join_options
    }

    pub fn client_world(&self) -> &World {
        self.client.world().unwrap_or(&self.fallback_world)
    }

    pub fn client_world_mut(&mut self) -> &mut World {
        match self.client.world_mut() {
            Some(world) => world,
            None => &mut self.fallback_world,
        }
    }

    pub fn local_player_id(&self) -> i32 {
        self.client.local_player_id().map(i32::from).unwrap_or(-1)
    }

    pub fn phase(&self) -> SessionPhase {
        phase_for(
            self.client.status(),
            self.client
                .world()
                .and_then(|world| world.get_local_player())
                .is_some(),
            self.error.is_some(),
        )
    }

    pub fn map_generation(&self) -> u64 {
        self.map_generation
    }

    pub fn status_string(&self) -> &str {
        match self.phase() {
            SessionPhase::Joining => "Joining the server",
            SessionPhase::Failed => self
                .error
                .as_deref()
                .unwrap_or("Disconnected from the server"),
            _ => self.client.status_string(),
        }
    }

    pub fn map_progress(&self) -> Option<f32> {
        self.client.map_receiving_progress()
    }

    pub fn map_size(&self) -> u32 {
        self.client.map_size()
    }

    pub fn map_received_bytes(&self) -> u64 {
        self.client.map_received_bytes()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn take_events(&mut self) -> Vec<NetEvent> {
        std::mem::take(&mut self.events)
    }

    pub fn set_input(&mut self, input: PlayerInput, weapon_input: WeaponInput) {
        self.pending_input = input;
        self.pending_weapon_input = weapon_input;
    }

    pub fn set_tool(&mut self, tool: ToolType) -> CoreResult<()> {
        let Some(world) = self.client.world_mut() else {
            return Err(raise("Cannot select a tool before the map is loaded"));
        };
        let changed = world
            .with_local_player_mut(|player, world| player.set_tool(world, tool))
            .ok_or_else(|| raise("Cannot select a tool without a local player"))?;
        changed?;
        self.client.send_tool()
    }

    pub fn reload(&mut self) -> CoreResult<()> {
        let Some(world) = self.client.world_mut() else {
            return Err(raise("Cannot reload before the map is loaded"));
        };
        let applied = world
            .with_local_player_mut(|player, world| player.reload(world))
            .is_some();
        if !applied {
            return Err(raise("Cannot reload without a local player"));
        }
        self.client.send_reload()
    }

    pub fn turn(&mut self, longitude: f32, latitude: f32) {
        if let Some(world) = self.client.world_mut() {
            let _ = world.with_local_player_mut(|player, _world| {
                player.turn(longitude, latitude);
            });
        }
    }

    pub fn send_chat(&mut self, text: &str, global: bool) -> CoreResult<()> {
        self.client.send_chat(text, global)
    }

    pub fn set_block_color(&mut self, color: IntVector3) -> CoreResult<()> {
        let Some(world) = self.client.world_mut() else {
            return Err(raise("Cannot set the block color before the map is loaded"));
        };
        world.with_local_player_mut(|player, _| player.set_held_block_color(color));
        self.client.send_held_block_color()
    }

    pub fn send_block_action(
        &mut self,
        position: IntVector3,
        action: BlockActionType,
    ) -> CoreResult<()> {
        self.client.send_block_action(position, action)
    }

    pub fn send_block_line(&mut self, start: IntVector3, end: IntVector3) -> CoreResult<()> {
        self.client.send_block_line(start, end)
    }

    pub fn send_grenade(&mut self, grenade: &Grenade) -> CoreResult<()> {
        self.client.send_grenade(grenade)
    }

    pub fn send_hit(&mut self, target: u8, hit_type: HitType) -> CoreResult<()> {
        self.client.send_hit(target, hit_type)
    }

    pub fn disconnect(&mut self) {
        self.client.disconnect();
    }

    /// Pumps the socket, sends client state and advances the predicted local
    /// world. Safe to call before the map arrives (it only polls).
    pub fn advance(&mut self, dt: f32) -> CoreResult<()> {
        if let Err(error) = self.client.do_events(0) {
            self.error.get_or_insert_with(|| error.to_string());
        }
        for event in self.client.take_events() {
            match event {
                NetEvent::Disconnected { reason } => {
                    self.error
                        .get_or_insert_with(|| format!("Disconnected: {reason}"));
                }
                NetEvent::MapLoaded => {
                    // Reset map/join flags so even a single-tick map rotation
                    // bumps `map_generation` and re-sends join.
                    self.map_loaded = false;
                    self.join_sent = false;
                }
                other => self.events.push(other),
            }
        }

        if self.error.is_some() {
            return Ok(());
        }

        if self.client.status() == NetClientStatus::Connecting {
            self.connect_elapsed += dt.max(0.0);
            if self.connect_elapsed >= CONNECT_TIMEOUT {
                self.error = Some("Connection timed out".to_owned());
                self.client.disconnect();
                return Ok(());
            }
        } else {
            self.connect_elapsed = 0.0;
        }

        if self.client.status() == NetClientStatus::ReceivingMap {
            self.map_loaded = false;
            self.join_sent = false;
        }

        if self.client.status() == NetClientStatus::Connected {
            if !self.map_loaded {
                self.map_loaded = true;
                self.map_generation = self.map_generation.wrapping_add(1);
            }
            if !self.join_sent {
                self.client.send_join(
                    self.join_options.team,
                    self.join_options.weapon,
                    &self.join_options.name,
                    0,
                )?;
                self.join_sent = true;
            }

            if self
                .client
                .world()
                .and_then(|world| world.get_local_player())
                .is_none()
            {
                return Ok(());
            }

            // Client-side prediction: run the local world with the same input
            // the server receives, then send the resulting transform.
            let input = self.pending_input;
            let weapon_input = self.pending_weapon_input;
            if let Some(world) = self.client.world_mut() {
                let _ = world.with_local_player_mut(|player, world| {
                    let _ = player.set_input(world, input);
                    let _ = player.set_weapon_input(world, weapon_input);
                });
                world.advance(dt)?;
            }

            self.client.send_player_input(input)?;
            self.client.send_weapon_input(weapon_input)?;

            self.send_clock += dt.max(0.0);
            if self.send_clock >= POSITION_SEND_INTERVAL {
                self.send_clock = 0.0;
                self.client.send_position()?;
                if let Some(front) = self
                    .client
                    .world()
                    .and_then(|world| world.get_local_player())
                    .map(|player| player.front())
                {
                    self.client.send_orientation(front)?;
                }
            }
        }

        Ok(())
    }
}

/// Pure phase mapping, kept separate so the state machine is testable.
fn phase_for(status: NetClientStatus, has_local_player: bool, failed: bool) -> SessionPhase {
    if failed {
        return SessionPhase::Failed;
    }
    match status {
        NetClientStatus::NotConnected => SessionPhase::Failed,
        NetClientStatus::Connecting => SessionPhase::Connecting,
        NetClientStatus::ReceivingMap => SessionPhase::ReceivingMap,
        NetClientStatus::Connected => {
            if has_local_player {
                SessionPhase::Playing
            } else {
                SessionPhase::Joining
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    use osp_client::{GameMap, GameModeType};
    use osp_server::NetworkServer;

    #[test]
    fn phase_mapping_covers_the_connection_lifecycle() {
        assert_eq!(
            phase_for(NetClientStatus::NotConnected, false, false),
            SessionPhase::Failed
        );
        assert_eq!(
            phase_for(NetClientStatus::Connecting, false, false),
            SessionPhase::Connecting
        );
        assert_eq!(
            phase_for(NetClientStatus::ReceivingMap, false, false),
            SessionPhase::ReceivingMap
        );
        assert_eq!(
            phase_for(NetClientStatus::Connected, false, false),
            SessionPhase::Joining
        );
        assert_eq!(
            phase_for(NetClientStatus::Connected, true, false),
            SessionPhase::Playing
        );
        assert_eq!(
            phase_for(NetClientStatus::Connected, true, true),
            SessionPhase::Failed
        );
    }

    #[test]
    fn empty_address_is_rejected() {
        assert!(GameSession::connect_with_options("   ", JoinOptions::default()).is_err());
    }

    #[test]
    fn remote_connect_starts_in_connecting_state() {
        // Port 1 on loopback is closed, but connect only sends a datagram; the
        // session exists immediately and no server is needed for this check.
        let session =
            GameSession::connect_with_options("aos://127.0.0.1:1:0.75", JoinOptions::default())
                .unwrap();
        assert!(session.is_remote());
        assert_eq!(session.phase(), SessionPhase::Connecting);
        assert!(session.local_player().is_none());
        assert_eq!(session.local_player_id(), -1);
        // The placeholder world keeps the app's accessors safe before the map.
        assert!(session.client_world().map().is_none());
        assert!(session.status_string().is_some());
    }

    #[test]
    fn local_session_keeps_the_offline_behaviour() {
        let mut game = GameSession::local(
            LocalMatch::new_with_maps(GameMap::new(), GameMap::new(), 1).unwrap(),
        );
        assert_eq!(game.phase(), SessionPhase::Local);
        assert!(game.phase().is_playing());
        assert!(game.local_eye().is_some());
        assert_eq!(game.local_health(), Some(100));
        game.set_tool(ToolType::Block).unwrap();
        assert_eq!(game.local_tool(), Some(ToolType::Block));
        game.reload().unwrap();
        game.advance(1.0 / 60.0).unwrap();
        // Local actions are not routed over the network.
        assert!(game.take_events().is_empty());
        assert_eq!(game.map_generation(), 0);
    }

    #[test]
    fn join_options_default_to_the_historical_join() {
        let options = JoinOptions::default();
        assert_eq!(options.team, 0);
        assert_eq!(options.weapon, WeaponType::Rifle);
        assert_eq!(options.name, "Player");
    }

    #[test]
    fn remote_join_uses_the_chosen_team_weapon_and_name() {
        let mut server =
            NetworkServer::bind_with_map(("127.0.0.1", 0), GameMap::new(), GameModeType::Ctf, 0)
                .unwrap();
        let port = server.local_addr().unwrap().port();
        let address = format!("aos://127.0.0.1:{port}:0.75");
        let options = JoinOptions {
            team: 1,
            weapon: WeaponType::Smg,
            name: "SmgGuy".to_owned(),
        };
        let mut session = GameSession::connect_with_options(&address, options).unwrap();
        assert!(session.is_remote());
        let GameSession::Remote(remote) = &session else {
            panic!("connect_with_options did not create a remote session");
        };
        assert_eq!(
            remote.join_options(),
            &JoinOptions {
                team: 1,
                weapon: WeaponType::Smg,
                name: "SmgGuy".to_owned(),
            }
        );

        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline && session.phase() != SessionPhase::Playing {
            let _ = session.advance(1.0 / 60.0);
            server.step().unwrap();
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(
            session.phase(),
            SessionPhase::Playing,
            "the session never joined: {}",
            session.status_string().unwrap_or("unknown")
        );

        let player_id = session.local_player_id();
        assert!(player_id >= 0, "no local player id");
        let world = server.local_server().world();
        let player = world
            .get_player(player_id as usize)
            .expect("the server did not spawn the joining player");
        assert_eq!(player.team_id(), 1);
        assert_eq!(player.weapon_type(), WeaponType::Smg);
        assert_eq!(
            world.player_persistent(player_id as usize).unwrap().name,
            "SmgGuy"
        );
    }
}
