//! Local, in-process server for testing the port without sockets.
//!
//! The server owns an authoritative [`World`] and a set of simple bots. It
//! emits the same `ServerPacket` values a real AoS server would send, so the
//! client path (`WorldSync`) can be exercised end to end.

#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use osp_client::game_mode::{CtfGameMode, TcGameMode, TcTerritory};
use osp_client::physics::{BlockActionType, HitType, HurtType, KillType, WeaponType};
use osp_client::{
    GameMap, GameModeType, GameProperties, Grenade, Player, Team, ToolType, World, WorldListener,
};
use osp_core::error::{CoreError, CoreResult};
use osp_core::math::{IntVector3, Vector3};
use osp_core::server_address::ProtocolVersion;
use osp_net::server::{
    CtfState, ModeState, ServerPacket, StateData, TcTerritoryState, TeamState, WorldUpdateEntry,
};

#[path = "../bots/mod.rs"]
pub mod bots;

use bots::{BOT_NAMES, Bot};

mod rules;
pub use rules::{DEFAULT_CTF_CAPTURE_LIMIT, DEFAULT_TC_CAPTURE_LIMIT, KillEvent, MatchRules};

mod local_match;
pub use local_match::LocalMatch;

pub mod cli;
mod network;
pub use network::{NetworkServer, ServerStatus};

/// Result of applying one client packet to the authoritative world.
///
/// `broadcasts` go to every joined player, `broadcasts_except_sender` to all
/// but the originating player (used for grenade echoes), and `targeted`
/// carries packets addressed to a single player slot (damage feedback).
#[derive(Debug, Default, Clone)]
pub struct ClientPacketOutcome {
    pub broadcasts: Vec<ServerPacket>,
    pub broadcasts_except_sender: Vec<ServerPacket>,
    pub targeted: Vec<(u8, ServerPacket)>,
}

/// Collects `player_killed_player` events during `World::advance`. The world
/// listener is owned by the world, so the server keeps a shared handle to the
/// event buffer.
#[derive(Clone, Default)]
struct KillLog(Rc<RefCell<Vec<KillEvent>>>);

impl KillLog {
    fn new() -> Self {
        Self::default()
    }

    fn drain(&self) -> Vec<KillEvent> {
        std::mem::take(&mut *self.0.borrow_mut())
    }
}

/// Block edits emitted by the server-side local player during `World::advance`.
#[derive(Debug, Clone, Copy)]
enum LocalBlockAction {
    One(IntVector3, BlockActionType),
    Line(IntVector3, IntVector3),
}

#[derive(Clone, Default)]
struct BlockLog(Rc<RefCell<Vec<LocalBlockAction>>>);

impl BlockLog {
    fn new() -> Self {
        Self::default()
    }

    fn drain(&self) -> Vec<LocalBlockAction> {
        std::mem::take(&mut *self.0.borrow_mut())
    }
}

struct KillListener {
    log: KillLog,
    blocks: BlockLog,
}

impl WorldListener for KillListener {
    fn player_killed_player(&mut self, killer_id: i32, victim_id: i32, kill_type: KillType) {
        self.log.0.borrow_mut().push(KillEvent {
            victim: victim_id,
            killer: killer_id,
            kill_type,
        });
    }

    fn local_player_block_action(&mut self, position: IntVector3, action: BlockActionType) {
        self.blocks
            .0
            .borrow_mut()
            .push(LocalBlockAction::One(position, action));
    }

    fn local_player_created_line_block(&mut self, start: IntVector3, end: IntVector3) {
        self.blocks
            .0
            .borrow_mut()
            .push(LocalBlockAction::Line(start, end));
    }
}

pub struct LocalServer {
    world: World,
    bots: Vec<Bot>,
    next_player_id: i32,
    /// Player slots reserved for connections that have not joined yet.
    reserved_player_ids: BTreeSet<i32>,
    name_counter: usize,
    rules: MatchRules,
    kill_log: KillLog,
    block_log: BlockLog,
    /// Block edits applied on behalf of the local player, sent to the client.
    local_block_events: Vec<ServerPacket>,
    /// Bot weapon-input changes since the last snapshot, broadcast like a
    /// remote player's `WeaponInput` so clients replay bot shots.
    bot_weapon_events: Vec<ServerPacket>,
}

impl LocalServer {
    /// Creates a CTF match on the given map.
    pub fn new(map: GameMap) -> Self {
        Self::new_with_mode(map, GameModeType::Ctf)
    }

    /// Creates a TC match on the given map.
    pub fn new_tc(map: GameMap) -> Self {
        Self::new_with_mode(map, GameModeType::Tc)
    }

    /// Creates a match with the requested game mode.
    pub fn new_with_mode(map: GameMap, mode: GameModeType) -> Self {
        let mut world = World::new(GameProperties::new(ProtocolVersion::V075));
        world.set_map(Some(map));
        world.set_team(
            0,
            Team {
                color: IntVector3::make(64, 96, 200),
                name: "Blue".to_owned(),
            },
        );
        world.set_team(
            1,
            Team {
                color: IntVector3::make(80, 180, 80),
                name: "Green".to_owned(),
            },
        );
        world.set_fog_color(IntVector3::make(128, 160, 190));

        let spawns = [base_position(&world, 0), base_position(&world, 1)];
        let ground = [
            ground_position(&world, team_base_xy(0).0, team_base_xy(0).1),
            ground_position(&world, team_base_xy(1).0, team_base_xy(1).1),
        ];
        let (_, rules) = match mode {
            GameModeType::Ctf => {
                let mut ctf = CtfGameMode::new();
                ctf.capture_limit = DEFAULT_CTF_CAPTURE_LIMIT;
                for (index, position) in ground.iter().enumerate() {
                    let team = ctf.team_mut(index);
                    team.base_pos = *position;
                    team.flag_pos = *position;
                }
                world.set_mode(Some(Box::new(ctf)));
                let mut rules = MatchRules::new(GameModeType::Ctf, DEFAULT_CTF_CAPTURE_LIMIT);
                rules.set_spawn_positions(spawns);
                (GameModeType::Ctf, rules)
            }
            GameModeType::Tc => {
                let mut tc = TcGameMode::new();
                tc.capture_limit = DEFAULT_TC_CAPTURE_LIMIT;
                for position in terrain_positions(&world) {
                    tc.add_territory(TcTerritory {
                        pos: position,
                        owner_team_id: 2,
                        capturing_team_id: -1,
                        progress_base_pos: 0.0,
                        progress_rate: 0.0,
                        progress_start_time: 0.0,
                    });
                }
                world.set_mode(Some(Box::new(tc)));
                let mut rules = MatchRules::new(GameModeType::Tc, DEFAULT_TC_CAPTURE_LIMIT);
                rules.set_spawn_positions(spawns);
                (GameModeType::Tc, rules)
            }
        };

        let kill_log = KillLog::new();
        let block_log = BlockLog::new();
        world.set_listener(Some(Box::new(KillListener {
            log: kill_log.clone(),
            blocks: block_log.clone(),
        })));

        Self {
            world,
            bots: Vec::new(),
            next_player_id: 0,
            reserved_player_ids: BTreeSet::new(),
            name_counter: 0,
            rules,
            kill_log,
            block_log,
            local_block_events: Vec::new(),
            bot_weapon_events: Vec::new(),
        }
    }

    pub fn world(&self) -> &World {
        &self.world
    }

    pub fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    pub fn num_bots(&self) -> usize {
        self.bots.len()
    }

    /// Spawns a player on the terrain and registers it in the world.
    pub fn spawn_player(&mut self, team: i32, weapon: WeaponType, name: &str) -> CoreResult<i32> {
        let player_id = self.reserve_player_id()?;
        self.spawn_player_with_id(player_id, team, weapon, name)
    }

    /// Reserves a player slot without spawning a world object.
    ///
    /// Network clients receive their slot ID in `StateData` before they send
    /// their `ExistingPlayer` join request, so the slot must be stable across
    /// that exchange.
    pub fn reserve_player_id(&mut self) -> CoreResult<i32> {
        for player_id in 0..32 {
            if self.reserved_player_ids.contains(&player_id) {
                continue;
            }
            if self.world.get_player(player_id as usize).is_some() {
                continue;
            }
            self.reserved_player_ids.insert(player_id);
            self.next_player_id = self.next_player_id.max(player_id + 1);
            return Ok(player_id);
        }
        Err(CoreError::new(
            "RuntimeError",
            "the server has no free player slots",
        ))
    }

    /// Spawns a player into a previously reserved slot.
    pub fn spawn_player_with_id(
        &mut self,
        player_id: i32,
        team: i32,
        weapon: WeaponType,
        name: &str,
    ) -> CoreResult<i32> {
        if player_id < 0 || player_id as usize >= self.world.num_player_slots() {
            return Err(CoreError::new(
                "RuntimeError",
                format!("player slot {player_id} is out of range"),
            ));
        }
        if self.world.get_player(player_id as usize).is_some() {
            return Err(CoreError::new(
                "RuntimeError",
                format!("player slot {player_id} is already occupied"),
            ));
        }
        self.reserved_player_ids.remove(&player_id);
        self.next_player_id = self.next_player_id.max(player_id + 1);

        let (x, y) = spawn_position(player_id, team);
        let position = standing_position(&self.world, x, y);

        let color = self.world.get_team(team).color;
        let mut player = Player::new(&self.world, player_id, weapon, team, position, color)?;
        player.set_tool(&mut self.world, ToolType::Weapon)?;
        self.world.set_player(player_id as usize, Some(player))?;

        if let Some(persistent) = self.world.player_persistent_mut(player_id as usize) {
            persistent.name = name.to_owned();
        }
        Ok(player_id)
    }

    /// Frees a reserved slot that was never spawned.
    pub fn release_player_id(&mut self, player_id: i32) {
        self.reserved_player_ids.remove(&player_id);
    }

    /// Spawns a bot on the terrain and registers it in the world.
    pub fn add_bot(&mut self, team: i32) -> CoreResult<i32> {
        let name = BOT_NAMES[self.name_counter % BOT_NAMES.len()];
        self.name_counter += 1;
        let player_id = self.spawn_player(team, WeaponType::Rifle, name)?;
        self.bots
            .push(Bot::new(player_id, (player_id as f32) * 0.7));
        Ok(player_id)
    }

    /// Sets a player's movement/fire input (used by the local human player).
    pub fn set_player_input(
        &mut self,
        player_id: i32,
        input: osp_client::PlayerInput,
        weapon_input: osp_client::WeaponInput,
    ) -> CoreResult<()> {
        self.world
            .with_player_mut(player_id as usize, |player, world| {
                let _ = player.set_input(world, input);
                let _ = player.set_weapon_input(world, weapon_input);
            })
            .ok_or_else(|| {
                CoreError::new("RuntimeError", format!("player {player_id} does not exist"))
            })?;
        Ok(())
    }

    pub fn spawn_default_bots(&mut self, count: usize) -> CoreResult<()> {
        for i in 0..count {
            self.add_bot((i % 2) as i32)?;
        }
        Ok(())
    }

    /// The authoritative round rules.
    pub fn rules(&self) -> &MatchRules {
        &self.rules
    }

    pub fn rules_mut(&mut self) -> &mut MatchRules {
        &mut self.rules
    }

    /// Removes a player from the match, dropping any carried intel first.
    pub fn disconnect_player(&mut self, player_id: i32) -> CoreResult<()> {
        if player_id < 0 || player_id as usize >= self.world.num_player_slots() {
            return Err(CoreError::new(
                "RuntimeError",
                format!("player {player_id} does not exist"),
            ));
        }
        self.rules
            .on_player_disconnected(&mut self.world, player_id);
        self.world.set_player(player_id as usize, None)?;
        self.bots.retain(|bot| bot.player_id() != player_id);
        self.reserved_player_ids.remove(&player_id);
        Ok(())
    }

    /// Advances bots and the authoritative world by `dt` seconds.
    pub fn advance(&mut self, dt: f32) -> CoreResult<()> {
        let goals: Vec<Option<Vector3>> = self
            .bots
            .iter()
            .map(|bot| self.bot_goal(bot.player_id()))
            .collect();
        let targets: Vec<Option<Vector3>> = self
            .bots
            .iter()
            .map(|bot| self.bot_target(bot.player_id()))
            .collect();
        let separations: Vec<Vector3> = self
            .bots
            .iter()
            .map(|bot| self.bot_separation(bot.player_id()))
            .collect();

        for ((bot, goal), (target, separation)) in self
            .bots
            .iter_mut()
            .zip(goals)
            .zip(targets.into_iter().zip(separations))
        {
            let index = bot.player_id() as usize;
            let position = self
                .world
                .get_player(index)
                .map(|player| player.position())
                .unwrap_or_else(Vector3::zero);
            let previous_weapon = bot.weapon_input();
            bot.update(dt, position, goal, target, separation);
            let yaw = bot.yaw();
            let input = bot.input();
            let weapon_input = bot.weapon_input();
            if weapon_input != previous_weapon {
                self.bot_weapon_events.push(ServerPacket::WeaponInput {
                    player_id: index as u8,
                    input: weapon_input,
                });
            }
            self.world.with_player_mut(index, |player, world| {
                player.set_orientation(Vector3::make(yaw.cos(), yaw.sin(), 0.0));
                let _ = player.set_input(world, input);
                let _ = player.set_weapon_input(world, weapon_input);
            });
        }

        self.world.advance(dt)?;
        self.apply_local_block_actions()?;
        let kills = self.kill_log.drain();
        self.rules.advance(&mut self.world, dt, &kills);
        Ok(())
    }

    /// Picks a bot objective: the enemy intel or base in CTF, the nearest
    /// neutral (then enemy) territory in TC.
    fn bot_goal(&self, player_id: i32) -> Option<Vector3> {
        let goal = self.bot_goal_raw(player_id)?;
        let angle = player_id as f32 * 1.7;
        Some(goal + Vector3::make(angle.cos() * 3.0, angle.sin() * 3.0, 0.0))
    }

    /// Nearest visible enemy eye, used to aim and decide whether to fire.
    fn bot_target(&self, player_id: i32) -> Option<Vector3> {
        let player = self.world.get_player(player_id as usize)?;
        if !player.is_alive() || player.is_spectator() {
            return None;
        }
        let eye = player.eye();
        let mut best: Option<(f32, usize)> = None;
        for index in 0..self.world.num_player_slots() {
            let Some(other) = self.world.get_player(index) else {
                continue;
            };
            if index == player_id as usize
                || !other.is_alive()
                || other.is_spectator()
                || other.team_id() == player.team_id()
            {
                continue;
            }
            let distance = horizontal_distance(player.position(), other.position());
            if distance > 120.0 {
                continue;
            }
            if best.map(|(best, _)| distance < best).unwrap_or(true) {
                best = Some((distance, index));
            }
        }
        let (distance, index) = best?;
        let other = self.world.get_player(index)?;
        let direction = (other.eye() - eye).normalize();
        if direction.length() < 0.5 {
            return None;
        }
        if let Some(map) = self.world.map() {
            let hit = map.cast_ray2(eye, direction, distance.ceil() as i32 + 1);
            if hit.hit && (hit.hit_pos - eye).length() < distance - 1.0 {
                return None;
            }
        }
        Some(other.eye())
    }

    /// A repulsion vector from nearby bots, so a group spreads out instead of
    /// standing inside one voxel.
    fn bot_separation(&self, player_id: i32) -> Vector3 {
        let Some(player) = self.world.get_player(player_id as usize) else {
            return Vector3::zero();
        };
        let position = player.position();
        let mut push = Vector3::zero();
        for bot in &self.bots {
            if bot.player_id() == player_id {
                continue;
            }
            let Some(other) = self.world.get_player(bot.player_id() as usize) else {
                continue;
            };
            let delta = Vector3::make(
                position.x - other.position().x,
                position.y - other.position().y,
                0.0,
            );
            let distance = delta.length();
            if distance > 0.001 && distance < 2.2 {
                push = push + delta * ((2.2 - distance) / distance);
            }
        }
        push
    }

    fn bot_goal_raw(&self, player_id: i32) -> Option<Vector3> {
        let player = self.world.get_player(player_id as usize)?;
        let team = player.team_id();
        if !(0..2).contains(&team) {
            return None;
        }
        let position = player.position();
        match self.rules.mode() {
            GameModeType::Ctf => {
                let ctf = self
                    .world
                    .get_mode()?
                    .as_any()
                    .downcast_ref::<CtfGameMode>()?;
                let own = ctf.team(team as usize);
                if own.has_intel && own.carrier == player_id as u32 {
                    return Some(own.base_pos);
                }
                let enemy = 1 - team as usize;
                let enemy_flag = ctf.team(enemy).flag_pos;
                let enemy_base = ctf.team(enemy).base_pos;
                if own.has_intel {
                    Some(enemy_base)
                } else if enemy_flag != enemy_base {
                    Some(enemy_flag)
                } else {
                    Some(enemy_base)
                }
            }
            GameModeType::Tc => {
                let tc = self
                    .world
                    .get_mode()?
                    .as_any()
                    .downcast_ref::<TcGameMode>()?;
                let mut nearest_neutral: Option<(f32, Vector3)> = None;
                let mut nearest_enemy: Option<(f32, Vector3)> = None;
                for index in 0..tc.num_territories() {
                    let Some(territory) = tc.territory(index) else {
                        continue;
                    };
                    if territory.owner_team_id == team {
                        continue;
                    }
                    let distance = horizontal_distance(territory.pos, position);
                    if territory.owner_team_id == 2 {
                        if nearest_neutral
                            .map(|(best, _)| distance < best)
                            .unwrap_or(true)
                        {
                            nearest_neutral = Some((distance, territory.pos));
                        }
                    } else if nearest_enemy
                        .map(|(best, _)| distance < best)
                        .unwrap_or(true)
                    {
                        nearest_enemy = Some((distance, territory.pos));
                    }
                }
                nearest_neutral.or(nearest_enemy).map(|(_, pos)| pos)
            }
        }
    }

    /// Packets a client needs when it first joins.
    pub fn initial_packets(&self) -> Vec<ServerPacket> {
        self.initial_packets_for(0)
    }

    /// Initial packet stream for a specific player slot.
    ///
    /// `StateData` must carry the recipient's own player ID: clients use it to
    /// select their local player. The trailing `WorldUpdate` is positional for
    /// V075, so every slot up to the highest spawned player is included.
    pub fn initial_packets_for(&self, player_id: u8) -> Vec<ServerPacket> {
        let mut packets = vec![ServerPacket::StateData(self.state_data_for(player_id))];
        for index in 0..self.next_player_id as usize {
            if let Some(player) = self.world.get_player(index) {
                packets.push(ServerPacket::CreatePlayer {
                    player_id: index as u8,
                    weapon: player.weapon_type() as u8,
                    team: player.team_id() as u8,
                    position: player.position(),
                    name: self
                        .world
                        .player_persistent(index)
                        .map(|p| p.name.clone())
                        .unwrap_or_default(),
                });
            }
        }
        packets.push(ServerPacket::WorldUpdate(self.world_update()));
        packets
    }

    /// A fresh `StateData` packet addressed to one player slot.
    pub fn state_data_packet(&self, player_id: u8) -> ServerPacket {
        ServerPacket::StateData(self.state_data_for(player_id))
    }

    /// Existing-player description for a spawned slot.
    pub fn existing_player_packet(&self, player_id: u8) -> Option<ServerPacket> {
        let index = player_id as usize;
        let player = self.world.get_player(index)?;
        Some(ServerPacket::ExistingPlayer {
            player_id,
            team: player.team_id().clamp(0, 1) as u8,
            weapon: player.weapon_type() as u8,
            tool: player.tool(),
            kills: self
                .world
                .player_persistent(index)
                .map(|p| p.kills.max(0) as u32)
                .unwrap_or(0),
            color: player.color(),
            name: self
                .world
                .player_persistent(index)
                .map(|p| p.name.clone())
                .unwrap_or_default(),
        })
    }

    /// Applies block edits emitted by the local player's tool to the
    /// authoritative world and queues the matching packets for the client.
    fn apply_local_block_actions(&mut self) -> CoreResult<()> {
        let Some(index) = self.world.local_player_index() else {
            return Ok(());
        };
        let actions = self.block_log.drain();
        for action in actions {
            match action {
                LocalBlockAction::One(position, action) => {
                    let color = self
                        .world
                        .get_player(index)
                        .map(|player| player.block_color())
                        .unwrap_or_default();
                    match action {
                        BlockActionType::Create => {
                            let stocks = self
                                .world
                                .get_player(index)
                                .map(|player| player.num_blocks())
                                .unwrap_or(0);
                            if stocks <= 0 {
                                continue;
                            }
                            self.world.create_block(position, color);
                            self.world
                                .with_player_mut(index, |player, _| player.used_blocks(1));
                        }
                        BlockActionType::Tool => {
                            self.world.destroy_block(&[position])?;
                            let spade = self
                                .world
                                .get_player(index)
                                .map(|player| player.tool() == ToolType::Spade)
                                .unwrap_or(false);
                            if spade {
                                self.world
                                    .with_player_mut(index, |player, _| player.got_block());
                            }
                        }
                        BlockActionType::Dig => {
                            self.world.destroy_block(&[
                                position,
                                IntVector3::make(position.x, position.y, position.z + 1),
                                IntVector3::make(
                                    position.x,
                                    position.y,
                                    (position.z - 1).max(0),
                                ),
                            ])?;
                        }
                        BlockActionType::Grenade => {
                            let mut cells = Vec::with_capacity(27);
                            for dz in -1..=1 {
                                for dy in -1..=1 {
                                    for dx in -1..=1 {
                                        if let Some(cell) =
                                            cell_offset(position, dx, dy, dz)
                                        {
                                            cells.push(cell);
                                        }
                                    }
                                }
                            }
                            self.world.destroy_block(&cells)?;
                        }
                    }
                    self.local_block_events.push(ServerPacket::BlockAction {
                        player_id: index as u8,
                        action: action as u8,
                        position,
                    });
                }
                LocalBlockAction::Line(start, end) => {
                    let cells = line_cells(start, end);
                    let stocks = self
                        .world
                        .get_player(index)
                        .map(|player| player.num_blocks())
                        .unwrap_or(0);
                    if cells.len() as i32 > stocks {
                        continue;
                    }
                    let color = self
                        .world
                        .get_player(index)
                        .map(|player| player.block_color())
                        .unwrap_or_default();
                    for cell in cells {
                        self.world.create_block(cell, color);
                    }
                    self.world.with_player_mut(index, |player, _| {
                        player.used_blocks(line_cells(start, end).len() as i32)
                    });
                    self.local_block_events.push(ServerPacket::BlockLine {
                        player_id: index as u8,
                        start,
                        end,
                    });
                }
            }
        }
        Ok(())
    }

    /// Per-tick update packet. Round events produced by `advance` are drained
    /// here, followed by a `StateData` refresh when scores or ownership
    /// changed, and finally the world transform update.
    pub fn snapshot(&mut self) -> Vec<ServerPacket> {
        let mut packets = self.rules.take_pending();
        packets.extend(self.local_block_events.drain(..));
        packets.extend(self.bot_weapon_events.drain(..));
        if self.rules.take_state_dirty() {
            packets.push(ServerPacket::StateData(self.state_data_for(0)));
        }
        packets.push(ServerPacket::WorldUpdate(self.world_update()));
        packets
    }

    fn world_update(&self) -> Vec<WorldUpdateEntry> {
        // V075 `WorldUpdate` entries are positional, so every slot up to the
        // last spawned player must be present. Missing players (disconnected)
        // are sent as zero transforms, which the client ignores.
        let mut entries = Vec::new();
        for index in 0..self.next_player_id as usize {
            let entry = match self.world.get_player(index) {
                Some(player) => WorldUpdateEntry {
                    player_id: index as u8,
                    position: player.position(),
                    front: player.front(),
                },
                None => WorldUpdateEntry {
                    player_id: index as u8,
                    position: Vector3::zero(),
                    front: Vector3::zero(),
                },
            };
            entries.push(entry);
        }
        entries
    }

    fn state_data_for(&self, player_id: u8) -> StateData {
        let team = |index: i32| {
            let t = self.world.get_team(index);
            TeamState {
                color: t.color,
                name: t.name.clone(),
            }
        };
        let mode = if let Some(ctf) = self
            .world
            .get_mode()
            .and_then(|mode| mode.as_any().downcast_ref::<CtfGameMode>())
        {
            ModeState::Ctf(CtfState {
                scores: [ctf.team(0).score as u8, ctf.team(1).score as u8],
                capture_limit: ctf.capture_limit as u8,
                has_intel: [ctf.team(0).has_intel, ctf.team(1).has_intel],
                carriers: [ctf.team(0).carrier as u8, ctf.team(1).carrier as u8],
                flag_pos: [ctf.team(0).flag_pos, ctf.team(1).flag_pos],
                base_pos: [ctf.team(0).base_pos, ctf.team(1).base_pos],
            })
        } else if let Some(tc) = self
            .world
            .get_mode()
            .and_then(|mode| mode.as_any().downcast_ref::<TcGameMode>())
        {
            let territories = (0..tc.num_territories())
                .filter_map(|index| {
                    tc.territory(index).map(|territory| TcTerritoryState {
                        pos: territory.pos,
                        owner: territory.owner_team_id.max(0) as u8,
                    })
                })
                .collect();
            ModeState::Tc(territories)
        } else {
            ModeState::Ctf(CtfState {
                scores: [0, 0],
                capture_limit: self.rules.capture_limit() as u8,
                has_intel: [false, false],
                carriers: [0, 0],
                flag_pos: [Vector3::zero(); 2],
                base_pos: [Vector3::zero(); 2],
            })
        };
        StateData {
            player_id,
            fog_color: self.world.get_fog_color(),
            teams: [team(0), team(1)],
            mode,
        }
    }
}

/// Team base centers on the 512×512 map.
fn team_base_xy(team: i32) -> (i32, i32) {
    match team {
        0 => (232, 232),
        _ => (280, 280),
    }
}

/// Terrain-following team base position (the player origin for standing on the
/// ground).
fn base_position(world: &World, team: i32) -> Vector3 {
    let (x, y) = team_base_xy(team);
    standing_position(world, x, y)
}

/// The top surface of the terrain column, for flags, checkpoints and pads.
fn ground_position(world: &World, x: i32, y: i32) -> Vector3 {
    Vector3::make(
        x as f32 + 0.5,
        y as f32 + 0.5,
        ground_height(world, x, y) as f32 + 1.01,
    )
}

/// Neutral TC points, spread over the playable area.
fn terrain_positions(world: &World) -> Vec<Vector3> {
    const POINTS: [(i32, i32); 5] = [(240, 240), (272, 240), (240, 272), (272, 272), (256, 256)];
    POINTS
        .iter()
        .map(|&(x, y)| ground_position(world, x, y))
        .collect()
}

/// Player origin height: the top of the player box is `2.25` units above its
/// feet, and the feet rest on the highest solid block. Spawn above the terrain
/// top so the fall resolves downward, matching the renderer's Z-up world.
fn standing_position(world: &World, x: i32, y: i32) -> Vector3 {
    Vector3::make(
        x as f32 + 0.5,
        y as f32 + 0.5,
        ground_height(world, x, y) as f32 + 2.4,
    )
}

fn spawn_position(player_id: i32, team: i32) -> (i32, i32) {
    let (base_x, base_y) = team_base_xy(team);
    let angle = player_id as f32 * 1.7;
    let radius = 2.0 + (player_id % 4) as f32 * 1.5;
    (
        (base_x as f32 + angle.cos() * radius) as i32,
        (base_y as f32 + angle.sin() * radius) as i32,
    )
}

fn horizontal_distance(a: Vector3, b: Vector3) -> f32 {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    (dx * dx + dy * dy).sqrt()
}

fn ground_height(world: &World, x: i32, y: i32) -> i32 {
    if let Some(map) = world.map() {
        for z in (0..map.depth() as i32).rev() {
            if map.is_solid(x.max(0), y.max(0), z) {
                return z;
            }
        }
    }
    0
}

impl LocalServer {
    /// Applies a client packet to the authoritative world on behalf of
    /// `player_id` (the session's player slot).
    ///
    /// The player ID carried inside the packet is ignored for attribution, so
    /// a peer cannot act for another player. The returned
    /// [`ClientPacketOutcome`] describes the packets the caller should
    /// broadcast or send to one recipient.
    pub fn apply_client_packet(
        &mut self,
        player_id: i32,
        packet: &ServerPacket,
    ) -> CoreResult<ClientPacketOutcome> {
        let mut outcome = ClientPacketOutcome::default();
        let index = self.require_player_for(player_id)?;
        match packet {
            ServerPacket::Position(position) => {
                let Some(position) = clamp_position(*position) else {
                    return Ok(outcome);
                };
                self.world.with_player_mut(index, |player, _| {
                    player.set_position(position);
                });
            }
            ServerPacket::Orientation(front) => {
                if !is_finite(*front) {
                    return Ok(outcome);
                }
                let length = (front.x * front.x + front.y * front.y + front.z * front.z).sqrt();
                if length < 1e-6 {
                    return Ok(outcome);
                }
                self.world.with_player_mut(index, |player, _| {
                    player.set_orientation(*front);
                });
            }
            ServerPacket::Input { input, .. } => {
                self.world.with_player_mut(index, |player, world| {
                    let _ = player.set_input(world, *input);
                });
                // piqueserver replays movement input to every other peer so
                // crouch/jump state and the remote weapon simulation match.
                outcome.broadcasts_except_sender.push(ServerPacket::Input {
                    player_id: index as u8,
                    input: *input,
                });
            }
            ServerPacket::WeaponInput { input, .. } => {
                self.world.with_player_mut(index, |player, world| {
                    let _ = player.set_weapon_input(world, *input);
                });
                // Broadcasting weapon input lets the other clients play the
                // remote player's shots and animations.
                outcome
                    .broadcasts_except_sender
                    .push(ServerPacket::WeaponInput {
                        player_id: index as u8,
                        input: *input,
                    });
            }
            ServerPacket::BlockAction {
                action, position, ..
            } => {
                let Some(position) = clamp_block_position(*position) else {
                    return Ok(outcome);
                };
                let color = self
                    .world
                    .get_player(index)
                    .map(|player| player.block_color())
                    .unwrap_or_default();
                match *action {
                    0 => {
                        let stocks = self
                            .world
                            .get_player(index)
                            .map(|player| player.num_blocks())
                            .unwrap_or(0);
                        if stocks <= 0 {
                            return Ok(outcome);
                        }
                        let replace = self
                            .world
                            .map()
                            .map(|map| map.is_solid_wrapped(position.x, position.y, position.z))
                            .unwrap_or(false);
                        self.world.create_block(position, color);
                        if !replace {
                            self.world
                                .with_player_mut(index, |player, _| player.used_blocks(1));
                        }
                    }
                    1 => {
                        self.world.destroy_block(&[position])?;
                        let spade = self
                            .world
                            .get_player(index)
                            .map(|player| player.tool() == ToolType::Spade)
                            .unwrap_or(false);
                        if spade {
                            self.world
                                .with_player_mut(index, |player, _| player.got_block());
                        }
                    }
                    2 => {
                        self.world.destroy_block(&[
                            position,
                            IntVector3::make(position.x, position.y, position.z + 1),
                            IntVector3::make(position.x, position.y, (position.z - 1).max(0)),
                        ])?;
                    }
                    3 => {
                        let mut cells = Vec::with_capacity(27);
                        for dz in -1..=1 {
                            for dy in -1..=1 {
                                for dx in -1..=1 {
                                    if let Some(cell) = cell_offset(position, dx, dy, dz) {
                                        cells.push(cell);
                                    }
                                }
                            }
                        }
                        self.world.destroy_block(&cells)?;
                    }
                    _ => {
                        return Err(CoreError::new(
                            "RuntimeError",
                            format!("invalid block action {action}"),
                        ));
                    }
                }
                outcome.broadcasts.push(ServerPacket::BlockAction {
                    player_id: index as u8,
                    action: *action,
                    position,
                });
            }
            ServerPacket::BlockLine { start, end, .. } => {
                let (Some(start), Some(end)) =
                    (clamp_block_position(*start), clamp_block_position(*end))
                else {
                    return Ok(outcome);
                };
                let color = self
                    .world
                    .get_player(index)
                    .map(|player| player.block_color())
                    .unwrap_or_default();
                let cells = line_cells(start, end);
                let stocks = self
                    .world
                    .get_player(index)
                    .map(|player| player.num_blocks())
                    .unwrap_or(0);
                if cells.len() as i32 > stocks {
                    return Ok(outcome);
                }
                for cell in &cells {
                    self.world.create_block(*cell, color);
                }
                self.world
                    .with_player_mut(index, |player, _| player.used_blocks(cells.len() as i32));
                outcome.broadcasts.push(ServerPacket::BlockLine {
                    player_id: index as u8,
                    start,
                    end,
                });
            }
            ServerPacket::Chat {
                chat_type, text, ..
            } => {
                let text = sanitize_chat(text);
                if !text.is_empty() {
                    outcome.broadcasts.push(ServerPacket::Chat {
                        player_id: index as u8,
                        chat_type: if *chat_type == 1 { 1 } else { 0 },
                        text,
                    });
                }
            }
            ServerPacket::Grenade {
                fuse,
                position,
                velocity,
                ..
            } => {
                if !is_finite(*position) || !is_finite(*velocity) || !fuse.is_finite() {
                    return Ok(outcome);
                }
                self.world
                    .add_grenade(Grenade::new(*position, *velocity, *fuse));
                outcome
                    .broadcasts_except_sender
                    .push(ServerPacket::Grenade {
                        player_id: index as u8,
                        fuse: *fuse,
                        position: *position,
                        velocity: *velocity,
                    });
            }
            ServerPacket::SetTool { tool, .. } => {
                let result = self
                    .world
                    .with_player_mut(index, |player, world| player.set_tool(world, *tool))
                    .ok_or_else(|| unknown_player(index))?;
                result?;
                outcome.broadcasts.push(ServerPacket::SetTool {
                    player_id: index as u8,
                    tool: *tool,
                });
            }
            ServerPacket::SetColour { color, .. } => {
                self.world.with_player_mut(index, |player, _| {
                    player.set_held_block_color(*color);
                });
                outcome.broadcasts.push(ServerPacket::SetColour {
                    player_id: index as u8,
                    color: *color,
                });
            }
            ServerPacket::WeaponReload { .. } => {
                self.world.with_player_mut(index, |player, world| {
                    let _ = player.reload(world);
                });
            }
            ServerPacket::ChangeWeapon { weapon, .. } => {
                let weapon = weapon_from_byte(*weapon)?;
                let result = self
                    .world
                    .with_player_mut(index, |player, world| player.set_weapon_type(world, weapon))
                    .ok_or_else(|| unknown_player(index))?;
                result?;
                outcome.broadcasts.push(ServerPacket::ChangeWeapon {
                    player_id: index as u8,
                    weapon: weapon as u8,
                });
            }
            ServerPacket::ChangeTeam { team, .. } => {
                if *team > 1 {
                    return Err(CoreError::new(
                        "RuntimeError",
                        format!("invalid team {team}"),
                    ));
                }
                let spawn = self.rules.spawn_position(*team as i32);
                let result = self
                    .world
                    .with_player_mut(index, |player, world| -> CoreResult<()> {
                        player.set_team(*team as i32);
                        player.set_position(spawn);
                        player.set_velocity(Vector3::zero());
                        player.set_hp(world, 100, HurtType::Fall, Vector3::zero());
                        player.restock(world);
                        Ok(())
                    })
                    .ok_or_else(|| unknown_player(index))?;
                result?;
                outcome.broadcasts.push(ServerPacket::ChangeTeam {
                    player_id: index as u8,
                    team: *team,
                });
            }
            other => {
                return Err(CoreError::new(
                    "RuntimeError",
                    format!("Unsupported client packet for the local server: {other:?}"),
                ));
            }
        }
        Ok(outcome)
    }

    /// Applies a hit reported by `shooter` against `target`.
    ///
    /// Wire hit values are 0 torso, 1 head, 2 arms, 3 legs and 4 melee. Damage
    /// comes from the shooter's current weapon (melee uses the vanilla 100
    /// damage) and a lethal hit goes through [`Player::killed_by`], so the
    /// round rules produce the `KillAction` and respawn on the next tick.
    pub fn apply_hit(
        &mut self,
        shooter: i32,
        target: i32,
        wire_hit_type: u8,
    ) -> CoreResult<ClientPacketOutcome> {
        let mut outcome = ClientPacketOutcome::default();
        if shooter == target {
            return Ok(outcome);
        }
        let target_index = self.require_player_for(target)?;
        let Some(target_player) = self.world.get_player(target_index) else {
            return Ok(outcome);
        };
        if !target_player.is_alive() {
            return Ok(outcome);
        }

        let hit_type = hit_type_from_byte(wire_hit_type)?;
        let weapon = self
            .world
            .get_player(shooter as usize)
            .map(|player| player.weapon().get_damage(hit_type, 0.0))
            .unwrap_or(0);
        let (damage, kill_type) = match wire_hit_type {
            0 => (weapon, KillType::Weapon),
            1 => (weapon, KillType::Headshot),
            2 | 3 => (weapon, KillType::Weapon),
            4 => (100, KillType::Melee),
            other => {
                return Err(CoreError::new(
                    "RuntimeError",
                    format!("invalid hit type {other}"),
                ));
            }
        };
        let source = self
            .world
            .get_player(shooter as usize)
            .map(|player| player.position())
            .unwrap_or_else(Vector3::zero);
        let health = target_player.health() - damage.max(0);

        if health <= 0 {
            let respawn = self.rules.respawn_delay().ceil() as i32;
            let result = self
                .world
                .with_player_mut(target_index, |player, world| {
                    player.killed_by(world, kill_type, shooter, respawn)
                })
                .ok_or_else(|| unknown_player(target_index))?;
            result?;
        } else {
            self.world.with_player_mut(target_index, |player, world| {
                player.set_hp(world, health, HurtType::Weapon, source);
            });
            outcome.targeted.push((
                target_index as u8,
                ServerPacket::SetHp {
                    hp: health.clamp(0, 100) as u8,
                    hurt_type: 1,
                    hurt_pos: source,
                },
            ));
        }
        Ok(outcome)
    }

    fn require_player_for(&self, player_id: i32) -> CoreResult<usize> {
        if player_id < 0 {
            return Err(unknown_player(0));
        }
        let index = player_id as usize;
        if self.world.get_player(index).is_none() {
            return Err(unknown_player(index));
        }
        Ok(index)
    }
}

fn unknown_player(index: usize) -> CoreError {
    CoreError::new(
        "RuntimeError",
        format!("player {index} does not exist on the server"),
    )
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

fn hit_type_from_byte(byte: u8) -> CoreResult<HitType> {
    Ok(match byte {
        0 => HitType::Torso,
        1 => HitType::Head,
        2 => HitType::Arms,
        3 => HitType::Legs,
        4 => HitType::Melee,
        other => {
            return Err(CoreError::new(
                "RuntimeError",
                format!("invalid hit type {other}"),
            ));
        }
    })
}

fn is_finite(value: Vector3) -> bool {
    value.x.is_finite() && value.y.is_finite() && value.z.is_finite()
}

/// Clamps a client-reported position into the playable volume. Returns `None`
/// for NaN/infinite input so the packet is dropped.
fn clamp_position(position: Vector3) -> Option<Vector3> {
    if !is_finite(position) {
        return None;
    }
    Some(Vector3::make(
        position.x.clamp(0.0, 511.999),
        position.y.clamp(0.0, 511.999),
        position.z.clamp(-512.0, 512.0),
    ))
}

fn clamp_block_position(position: IntVector3) -> Option<IntVector3> {
    if position.x < 0
        || position.y < 0
        || position.z < 0
        || position.x >= 512
        || position.y >= 512
        || position.z >= 63
    {
        return None;
    }
    Some(position)
}

fn cell_offset(base: IntVector3, dx: i32, dy: i32, dz: i32) -> Option<IntVector3> {
    clamp_block_position(IntVector3::make(base.x + dx, base.y + dy, base.z + dz))
}

/// Cells along a 3D line, inclusive of both ends.
fn line_cells(start: IntVector3, end: IntVector3) -> Vec<IntVector3> {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let dz = end.z - start.z;
    let steps = dx.abs().max(dy.abs()).max(dz.abs()).min(512);
    if steps == 0 {
        return vec![start];
    }
    let mut cells = Vec::with_capacity(steps as usize + 1);
    for step in 0..=steps {
        let t = step as f32 / steps as f32;
        let cell = IntVector3::make(
            start.x + (dx as f32 * t).round() as i32,
            start.y + (dy as f32 * t).round() as i32,
            start.z + (dz as f32 * t).round() as i32,
        );
        if clamp_block_position(cell).is_some() {
            cells.push(cell);
        }
    }
    cells
}

/// Vanilla chat limit (`MAX_CHAT_SIZE` minus slack): strip NULs and truncate
/// to 108 characters.
fn sanitize_chat(text: &str) -> String {
    text.chars().filter(|&ch| ch != '\0').take(108).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use osp_client::{PlayerInput, WeaponInput};

    fn server() -> LocalServer {
        let mut server = LocalServer::new(GameMap::new());
        server.spawn_default_bots(3).unwrap();
        server
    }

    #[test]
    fn spawns_bots_on_the_ground() {
        let server = server();
        assert_eq!(server.num_bots(), 3);
        for id in 0..3 {
            let player = server.world().get_player(id).unwrap();
            assert!(player.position().z > -3.0);
            assert_eq!(player.team_id(), (id % 2) as i32);
        }
    }

    #[test]
    fn bots_stay_on_the_small_island() {
        let mut server = LocalServer::new(GameMap::procedural_small());
        server.spawn_default_bots(10).unwrap();
        for _ in 0..300 {
            server.advance(1.0 / 60.0).unwrap();
        }
        let map = server.world().map().unwrap();
        for id in 0..10 {
            let player = server.world().get_player(id).unwrap();
            let position = player.position();
            let mut ground = 0;
            for z in (0..map.depth() as i32).rev() {
                if map.is_solid(position.x as i32, position.y as i32, z) {
                    ground = z;
                    break;
                }
            }
            assert!(
                position.z > ground as f32 + 1.0 && position.z < ground as f32 + 3.0,
                "bot {id} is not standing on the terrain: {position:?} ground={ground}"
            );
            assert!(
                (GameMap::SMALL_MIN..GameMap::SMALL_MAX).contains(&(position.x as i32))
                    && (GameMap::SMALL_MIN..GameMap::SMALL_MAX).contains(&(position.y as i32)),
                "bot {id} left the island: {position:?}"
            );
        }
    }

    #[test]
    fn bots_do_not_fire_without_targets() {
        let mut server = LocalServer::new(GameMap::new());
        server.add_bot(0).unwrap();
        for _ in 0..600 {
            server.advance(1.0 / 60.0).unwrap();
            for packet in server.snapshot() {
                if let ServerPacket::WeaponInput { input, .. } = packet {
                    assert!(!input.primary, "a bot fired at the air");
                }
            }
        }
    }

    #[test]
    fn bots_fire_at_visible_enemies() {
        let mut server = LocalServer::new(GameMap::new());
        let a = server.add_bot(0).unwrap();
        let b = server.add_bot(1).unwrap();
        server
            .world_mut()
            .with_player_mut(a as usize, |player, _| {
                player.set_position(Vector3::make(240.0, 240.0, 1.5));
            });
        server
            .world_mut()
            .with_player_mut(b as usize, |player, _| {
                player.set_position(Vector3::make(262.0, 240.0, 1.5));
            });

        let mut saw_fire = false;
        for _ in 0..300 {
            server.advance(1.0 / 60.0).unwrap();
            for packet in server.snapshot() {
                if let ServerPacket::WeaponInput { input, .. } = packet {
                    saw_fire |= input.primary;
                }
            }
        }
        assert!(saw_fire, "two facing bots never fired");
    }

    #[test]
    fn bots_move_over_time() {
        let mut server = server();
        let before: Vec<Vector3> = (0..3)
            .map(|id| server.world().get_player(id).unwrap().position())
            .collect();
        server.advance(1.0).unwrap();
        let after: Vec<Vector3> = (0..3)
            .map(|id| server.world().get_player(id).unwrap().position())
            .collect();
        assert!(before != after);
    }

    #[test]
    fn human_player_receives_input() {
        let mut server = LocalServer::new(GameMap::new());
        let id = server.spawn_player(0, WeaponType::Rifle, "Player").unwrap();
        let before = server.world().get_player(id as usize).unwrap().position();
        server
            .set_player_input(
                id,
                PlayerInput {
                    move_forward: true,
                    sprint: true,
                    ..Default::default()
                },
                WeaponInput::default(),
            )
            .unwrap();
        server.advance(1.0).unwrap();
        let after = server.world().get_player(id as usize).unwrap().position();
        assert_ne!(before, after);
    }

    #[test]
    fn initial_packets_include_state_and_players() {
        let server = server();
        let packets = server.initial_packets();
        assert!(matches!(packets[0], ServerPacket::StateData(_)));
        assert!(
            packets
                .iter()
                .any(|p| matches!(p, ServerPacket::CreatePlayer { .. }))
        );
        assert!(
            packets
                .iter()
                .any(|p| matches!(p, ServerPacket::WorldUpdate(_)))
        );
    }

    #[test]
    fn client_packets_mutate_the_authoritative_world() {
        let mut server = LocalServer::new(GameMap::new());
        let player = server
            .spawn_player(0, WeaponType::Rifle, "shooter")
            .unwrap();
        let target = server.spawn_player(1, WeaponType::Rifle, "victim").unwrap();

        // Positions are clamped into the map.
        server
            .apply_client_packet(
                player,
                &ServerPacket::Position(Vector3::make(700.0, -5.0, 10.0)),
            )
            .unwrap();
        let position = server
            .world()
            .get_player(player as usize)
            .unwrap()
            .position();
        assert!((0.0..512.0).contains(&position.x));
        assert!((0.0..512.0).contains(&position.y));

        // Chat is re-attributed to the session's player, not the wire ID.
        let outcome = server
            .apply_client_packet(
                player,
                &ServerPacket::Chat {
                    player_id: 99,
                    chat_type: 0,
                    text: "hello".to_owned(),
                },
            )
            .unwrap();
        assert!(matches!(
            outcome.broadcasts.first(),
            Some(ServerPacket::Chat { player_id, text, .. })
                if *player_id == player as u8 && text == "hello"
        ));

        // A headshot kills through the normal player-damage/rules path.
        let outcome = server.apply_hit(player, target, 1).unwrap();
        assert!(outcome.targeted.is_empty(), "lethal hits send no SetHp");
        assert_eq!(
            server.world().get_player(target as usize).unwrap().health(),
            0
        );
        server.advance(0.0).unwrap();
        let packets = server.snapshot();
        assert!(
            packets.iter().any(|packet| matches!(
                packet,
                ServerPacket::KillAction {
                    victim,
                    killer,
                    kill_type: 1,
                    ..
                } if *victim == target as u8 && *killer == player as u8
            )),
            "no headshot KillAction: {packets:?}"
        );
    }

    #[test]
    fn input_packets_are_broadcast_to_other_players_only() {
        let mut server = LocalServer::new(GameMap::new());
        let player = server.spawn_player(0, WeaponType::Rifle, "sender").unwrap();

        let input = PlayerInput {
            move_forward: true,
            ..Default::default()
        };
        let outcome = server
            .apply_client_packet(
                player,
                &ServerPacket::Input {
                    player_id: 9,
                    input,
                },
            )
            .unwrap();
        assert!(outcome.broadcasts.is_empty(), "input must not echo");
        assert_eq!(outcome.broadcasts_except_sender.len(), 1);
        assert!(matches!(
            outcome.broadcasts_except_sender[0],
            ServerPacket::Input { player_id, input: sent }
                if player_id == player as u8 && sent == input
        ));

        let weapon_input = WeaponInput {
            primary: true,
            secondary: false,
        };
        let outcome = server
            .apply_client_packet(
                player,
                &ServerPacket::WeaponInput {
                    player_id: 9,
                    input: weapon_input,
                },
            )
            .unwrap();
        assert!(outcome.broadcasts.is_empty(), "weapon input must not echo");
        assert_eq!(outcome.broadcasts_except_sender.len(), 1);
        assert!(matches!(
            outcome.broadcasts_except_sender[0],
            ServerPacket::WeaponInput { player_id, input: sent }
                if player_id == player as u8 && sent == weapon_input
        ));

        // The authoritative world still applies the input.
        let authoritative = server.world().get_player(player as usize).unwrap();
        assert_eq!(authoritative.input(), input);
        assert_eq!(authoritative.weapon_input(), weapon_input);
    }
}
