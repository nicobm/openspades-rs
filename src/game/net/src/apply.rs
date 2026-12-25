//! Applies decoded server packets to a [`World`].
//!
//! This is the Rust equivalent of the `World` side of
//! `NetClient::HandleGamePacket`: it spawns/updates players, applies block
//! edits and keeps CTF/TC state in sync. Transport and the map download
//! sequence remain in the networking layer.

use std::time::Instant;

use osp_client::game_mode::{CtfGameMode, TcGameMode, TcTerritory};
use osp_client::physics::{HurtType, KillType, WeaponType};
use osp_client::{Grenade, Player, Team, ToolType, World};
use osp_core::error::{CoreError, CoreResult};
use osp_core::math::{IntVector3, Vector3};

use crate::server::{ModeState, ServerPacket, StateData};

/// Default server snapshot interval (60 Hz) before adaptive samples arrive.
const INTERPOLATION_INTERVAL: f32 = 1.0 / 60.0;
/// Lower bound for the adaptive interpolation window (~120 Hz).
const MIN_INTERPOLATION_INTERVAL: f32 = 1.0 / 120.0;
/// Upper bound for the adaptive interpolation window (250 ms).
const MAX_INTERPOLATION_INTERVAL: f32 = 0.25;
/// Smoothing factor for the exponential moving average of snapshot spacing
/// and jitter.
const JITTER_EMA_ALPHA: f32 = 0.2;
/// Movement larger than this between snapshots is a respawn/teleport and must
/// snap instead of sliding across the map.
const SNAP_DISTANCE: f32 = 10.0;

fn err(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

fn weapon_from_byte(byte: u8) -> CoreResult<WeaponType> {
    Ok(match byte {
        0 => WeaponType::Rifle,
        1 => WeaponType::Smg,
        2 => WeaponType::Shotgun,
        other => return Err(err(format!("Received invalid weapon: {other}"))),
    })
}

/// A `World` plus the state that only exists on the client side while packets
/// arrive (last known transforms and a pending block color).
pub struct WorldSync {
    pub world: World,
    /// Latest snapshot transform for each slot (also used to spawn players
    /// described by `ExistingPlayer`).
    saved_positions: Vec<Vector3>,
    saved_fronts: Vec<Vector3>,
    /// Transform from the previous snapshot, interpolated towards `saved_*`.
    previous_positions: Vec<Vector3>,
    previous_fronts: Vec<Vector3>,
    /// Arrival time of the latest snapshot; `None` means "snap on next apply".
    snapshot_times: Vec<Option<Instant>>,
    /// Smoothed snapshot inter-arrival interval per slot (seconds).
    snapshot_intervals: Vec<f32>,
    /// Smoothed inter-arrival jitter (`|dt - interval|`) per slot (seconds).
    snapshot_jitter: Vec<f32>,
    pending_block_color: IntVector3,
}

impl WorldSync {
    pub fn new(world: World) -> Self {
        let slots = world.num_player_slots();
        Self {
            world,
            saved_positions: vec![Vector3::zero(); slots],
            saved_fronts: vec![Vector3::zero(); slots],
            previous_positions: vec![Vector3::zero(); slots],
            previous_fronts: vec![Vector3::zero(); slots],
            snapshot_times: vec![None; slots],
            snapshot_intervals: vec![INTERPOLATION_INTERVAL; slots],
            snapshot_jitter: vec![0.0; slots],
            pending_block_color: IntVector3::default(),
        }
    }

    pub fn saved_position(&self, player_id: usize) -> Option<Vector3> {
        self.saved_positions.get(player_id).copied()
    }

    pub fn apply(&mut self, packet: ServerPacket) -> CoreResult<()> {
        self.apply_at(packet, Instant::now())
    }

    /// Applies a packet with an explicit arrival time, so interpolation is
    /// testable without sleeping. [`WorldSync::apply`] passes `Instant::now()`.
    pub fn apply_at(&mut self, packet: ServerPacket, now: Instant) -> CoreResult<()> {
        match packet {
            ServerPacket::Position(position) => {
                if let Some(index) = self.world.local_player_index() {
                    self.world
                        .with_player_mut(index, |player, _| player.set_position(position));
                }
            }
            ServerPacket::Orientation(front) => {
                if let Some(index) = self.world.local_player_index() {
                    self.world
                        .with_player_mut(index, |player, _| player.set_orientation(front));
                }
            }
            ServerPacket::WorldUpdate(entries) => {
                for entry in entries {
                    let index = entry.player_id as usize;
                    if index >= self.saved_positions.len() {
                        continue;
                    }
                    let old_position = self.saved_positions[index];
                    let old_front = self.saved_fronts[index];
                    let had_previous =
                        old_position != Vector3::zero() || old_front != Vector3::zero();

                    self.saved_positions[index] = entry.position;
                    self.saved_fronts[index] = entry.front;

                    if self.world.local_player_index() == Some(index) {
                        continue;
                    }
                    let nonzero =
                        entry.position != Vector3::zero() || entry.front != Vector3::zero();
                    if !nonzero {
                        // A zero entry means the slot is empty; keep the last
                        // transform until `PlayerLeft` removes the player.
                        continue;
                    }

                    let previous_time = self.snapshot_times[index];
                    let jump = (entry.position - old_position).length();
                    if had_previous && previous_time.is_some() && jump <= SNAP_DISTANCE {
                        self.previous_positions[index] = old_position;
                        self.previous_fronts[index] = old_front;
                        if let Some(prev_at) = previous_time {
                            let raw_dt = now.saturating_duration_since(prev_at).as_secs_f32();
                            if raw_dt > 0.0 {
                                let clamped_dt = raw_dt
                                    .clamp(MIN_INTERPOLATION_INTERVAL, MAX_INTERPOLATION_INTERVAL);
                                let mean = self.snapshot_intervals[index];
                                let deviation = (clamped_dt - mean).abs();
                                self.snapshot_intervals[index] =
                                    mean + JITTER_EMA_ALPHA * (clamped_dt - mean);
                                let jitter = self.snapshot_jitter[index];
                                self.snapshot_jitter[index] =
                                    jitter + JITTER_EMA_ALPHA * (deviation - jitter);
                            }
                        }
                    } else {
                        // No previous snapshot, or a respawn/teleport: show the
                        // new transform immediately instead of sliding there.
                        self.previous_positions[index] = entry.position;
                        self.previous_fronts[index] = entry.front;
                    }
                    self.snapshot_times[index] = Some(now);

                    self.world.with_player_mut(index, |player, _| {
                        player.set_position(entry.position);
                        player.set_orientation(entry.front);
                    });
                }
            }
            ServerPacket::Input { player_id, input } => {
                let index = player_id as usize;
                if self.world.local_player_index() == Some(index) {
                    if input.jump {
                        self.world
                            .with_player_mut(index, |player, world| player.force_jump(world));
                    }
                } else {
                    self.world.with_player_mut(index, |player, world| {
                        let _ = player.set_input(world, input);
                    });
                }
            }
            ServerPacket::WeaponInput { player_id, input } => {
                let index = player_id as usize;
                if self.world.local_player_index() != Some(index) {
                    self.world.with_player_mut(index, |player, world| {
                        let _ = player.set_weapon_input(world, input);
                    });
                }
            }
            ServerPacket::SetHp {
                hp,
                hurt_type,
                hurt_pos,
            } => {
                if let Some(index) = self.world.local_player_index() {
                    let hurt = if hurt_type == 0 {
                        HurtType::Fall
                    } else {
                        HurtType::Weapon
                    };
                    self.world.with_player_mut(index, |player, world| {
                        player.set_hp(world, hp as i32, hurt, hurt_pos);
                    });
                }
            }
            ServerPacket::Grenade {
                player_id: _,
                fuse,
                position,
                velocity,
            } => {
                self.world
                    .add_grenade(Grenade::new(position, velocity, fuse));
            }
            ServerPacket::SetTool { player_id, tool } => {
                self.world
                    .with_player_mut(player_id as usize, |player, world| {
                        let _ = player.set_tool(world, tool);
                    });
            }
            ServerPacket::SetColour { player_id, color } => {
                let index = player_id as usize;
                let applied = self
                    .world
                    .with_player_mut(index, |player, _| player.set_held_block_color(color))
                    .is_some();
                if !applied {
                    self.pending_block_color = color;
                }
            }
            ServerPacket::ExistingPlayer {
                player_id,
                team,
                weapon,
                tool,
                kills,
                color,
                name,
            } => {
                let index = player_id as usize;
                let weapon = weapon_from_byte(weapon)?;
                let team_color = self.world.get_team(team as i32).color;
                let position = self
                    .saved_positions
                    .get(index)
                    .copied()
                    .unwrap_or_else(Vector3::zero);
                let mut player = Player::new(
                    &self.world,
                    player_id as i32,
                    weapon,
                    team as i32,
                    position,
                    team_color,
                )?;
                player.set_held_block_color(color);
                player.set_tool(&mut self.world, tool)?;
                self.world.set_player(index, Some(player))?;
                self.reset_interpolation(index);
                if let Some(persistent) = self.world.player_persistent_mut(index) {
                    persistent.name = name;
                    persistent.kills = kills as i32;
                }
            }
            ServerPacket::CreatePlayer {
                player_id,
                weapon,
                team,
                position,
                name,
            } => {
                let index = player_id as usize;
                let weapon = weapon_from_byte(weapon)?;
                let team_color = self.world.get_team(team as i32).color;
                let mut player = Player::new(
                    &self.world,
                    player_id as i32,
                    weapon,
                    team as i32,
                    position,
                    team_color,
                )?;
                player.set_position(position);
                self.world.set_player(index, Some(player))?;
                if let Some(saved) = self.saved_positions.get_mut(index) {
                    *saved = position;
                }
                if let Some(saved) = self.saved_fronts.get_mut(index) {
                    *saved = Vector3::zero();
                }
                self.reset_interpolation(index);
                if !name.is_empty() {
                    if let Some(persistent) = self.world.player_persistent_mut(index) {
                        persistent.name = name;
                    }
                }
            }
            ServerPacket::BlockAction {
                player_id,
                action,
                position,
            } => {
                let index = player_id as usize;
                let color = self
                    .world
                    .get_player(index)
                    .map(|player| player.block_color())
                    .unwrap_or(self.pending_block_color);

                match action {
                    0 => {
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
                        let cells = [
                            IntVector3::make(position.x, position.y, position.z - 1),
                            position,
                            IntVector3::make(position.x, position.y, position.z + 1),
                        ];
                        self.world.destroy_block(&cells)?;
                    }
                    3 => {
                        let mut cells = Vec::with_capacity(27);
                        for x in -1..=1 {
                            for y in -1..=1 {
                                for z in -1..=1 {
                                    cells.push(IntVector3::make(
                                        position.x + x,
                                        position.y + y,
                                        position.z + z,
                                    ));
                                }
                            }
                        }
                        self.world.destroy_block(&cells)?;
                    }
                    other => return Err(err(format!("Received invalid block action: {other}"))),
                }
            }
            ServerPacket::BlockLine {
                player_id,
                start,
                end,
            } => {
                let index = player_id as usize;
                let color = self
                    .world
                    .get_player(index)
                    .map(|player| player.block_color())
                    .unwrap_or(self.pending_block_color);
                let cells = self.world.cube_line(start, end, 50)?;
                let mut created = 0;
                for cell in cells {
                    let solid = self
                        .world
                        .map()
                        .map(|map| map.is_solid(cell.x, cell.y, cell.z))
                        .unwrap_or(false);
                    if !solid {
                        self.world.create_block(cell, color);
                        created += 1;
                    }
                }
                if created > 0 {
                    self.world
                        .with_player_mut(index, |player, _| player.used_blocks(created));
                }
            }
            ServerPacket::MoveObject {
                object_type,
                state,
                position,
            } => self.apply_move_object(object_type, state, position)?,
            ServerPacket::StateData(state) => self.apply_state_data(state),
            ServerPacket::KillAction {
                victim,
                killer,
                kill_type,
                respawn_time,
            } => {
                let kill_type = match kill_type {
                    0 => KillType::Weapon,
                    1 => KillType::Headshot,
                    2 => KillType::Melee,
                    3 => KillType::Grenade,
                    4 => KillType::Fall,
                    5 => KillType::TeamChange,
                    6 => KillType::ClassChange,
                    other => return Err(err(format!("Received invalid kill type: {other}"))),
                };
                let killer_id = match kill_type {
                    KillType::Fall | KillType::TeamChange | KillType::ClassChange => victim,
                    _ => killer,
                };
                if let Some(result) =
                    self.world
                        .with_player_mut(victim as usize, |player, world| {
                            player.killed_by(
                                world,
                                kill_type,
                                killer_id as i32,
                                respawn_time as i32,
                            )
                        })
                {
                    result?;
                }
                if killer_id != victim {
                    if let Some(persistent) = self.world.player_persistent_mut(killer_id as usize) {
                        persistent.kills += 1;
                    }
                }
            }
            ServerPacket::PlayerLeft { player_id } => {
                let index = player_id as usize;
                self.world.set_player(index, None)?;
                if let Some(saved) = self.saved_positions.get_mut(index) {
                    *saved = Vector3::zero();
                }
                if let Some(saved) = self.saved_fronts.get_mut(index) {
                    *saved = Vector3::zero();
                }
                self.reset_interpolation(index);
                if let Some(persistent) = self.world.player_persistent_mut(index) {
                    persistent.kills = 0;
                }
            }
            ServerPacket::Restock => {
                if let Some(index) = self.world.local_player_index() {
                    self.world
                        .with_player_mut(index, |player, world| player.restock(world));
                }
            }
            ServerPacket::WeaponReload {
                player_id,
                clip,
                stock,
            } => {
                let index = player_id as usize;
                if self.world.local_player_index() == Some(index) {
                    if clip != 255 {
                        self.world.with_player_mut(index, |player, _| {
                            player.reload_done(clip as i32, stock as i32)
                        });
                    }
                } else {
                    self.world
                        .with_player_mut(index, |player, world| player.reload(world));
                }
            }
            ServerPacket::ChangeTeam { player_id, team } => {
                self.world
                    .with_player_mut(player_id as usize, |player, _| player.set_team(team as i32));
            }
            ServerPacket::ChangeWeapon { player_id, weapon } => {
                let weapon = weapon_from_byte(weapon)?;
                if let Some(result) = self
                    .world
                    .with_player_mut(player_id as usize, |player, world| {
                        player.set_weapon_type(world, weapon)
                    })
                {
                    result?;
                }
            }
            ServerPacket::FogColour(color) => self.world.set_fog_color(color),
            ServerPacket::TerritoryCapture {
                territory_id,
                winning: _,
                state,
            } => {
                if let Some(tc) = self
                    .world
                    .get_mode_mut()
                    .and_then(|mode| mode.as_any_mut().downcast_mut::<TcGameMode>())
                {
                    if let Some(territory) = tc.territory_mut(territory_id as usize) {
                        territory.owner_team_id = state as i32;
                        territory.progress_base_pos = 0.0;
                        territory.progress_rate = 0.0;
                        territory.progress_start_time = 0.0;
                        territory.capturing_team_id = -1;
                    }
                }
            }
            ServerPacket::ProgressBar {
                territory_id,
                capturing_team,
                rate,
                progress,
            } => {
                let time = self.world.get_time();
                if let Some(tc) = self
                    .world
                    .get_mode_mut()
                    .and_then(|mode| mode.as_any_mut().downcast_mut::<TcGameMode>())
                {
                    if let Some(territory) = tc.territory_mut(territory_id as usize) {
                        territory.progress_base_pos = progress;
                        territory.progress_rate =
                            rate as f32 * osp_client::physics::TC_CAPTURE_RATE;
                        territory.progress_start_time = time;
                        territory.capturing_team_id = capturing_team as i32;
                    }
                }
            }
            ServerPacket::IntelCapture { player_id, winning } => {
                let team = self
                    .world
                    .get_player(player_id as usize)
                    .map(|p| p.team_id());
                if let (Some(team), Some(ctf)) = (
                    team,
                    self.world
                        .get_mode_mut()
                        .and_then(|mode| mode.as_any_mut().downcast_mut::<CtfGameMode>()),
                ) {
                    let team = ctf.team_mut(team as usize);
                    team.has_intel = false;
                    team.score = team.score.saturating_add(1);
                    if winning {
                        ctf.reset_team_score_and_intel_holding_status();
                    }
                }
            }
            ServerPacket::IntelPickup { player_id } => {
                let team = self
                    .world
                    .get_player(player_id as usize)
                    .map(|p| p.team_id());
                if let (Some(team), Some(ctf)) = (
                    team,
                    self.world
                        .get_mode_mut()
                        .and_then(|mode| mode.as_any_mut().downcast_mut::<CtfGameMode>()),
                ) {
                    let team = ctf.team_mut(team as usize);
                    team.has_intel = true;
                    team.carrier = player_id as u32;
                }
            }
            ServerPacket::IntelDrop {
                player_id,
                position,
            } => {
                let team = self
                    .world
                    .get_player(player_id as usize)
                    .map(|p| p.team_id());
                if let (Some(team), Some(ctf)) = (
                    team,
                    self.world
                        .get_mode_mut()
                        .and_then(|mode| mode.as_any_mut().downcast_mut::<CtfGameMode>()),
                ) {
                    ctf.team_mut(team as usize).has_intel = false;
                    ctf.team_mut(1 - team as usize).flag_pos = position;
                }
            }
            // Transport/handshake and UI-only packets are handled elsewhere.
            ServerPacket::Chat { .. }
            | ServerPacket::MapStart { .. }
            | ServerPacket::MapChunk(_)
            | ServerPacket::HandshakeInit { .. }
            | ServerPacket::ExtensionInfo(_)
            | ServerPacket::VersionGet { .. }
            | ServerPacket::Unknown(_) => {}
        }
        Ok(())
    }

    /// Effective adaptive interpolation window for `player_id` in seconds.
    ///
    /// Tracks the smoothed inter-arrival interval of `WorldUpdate` snapshots
    /// plus a smoothed jitter margin, clamped to
    /// `[MIN_INTERPOLATION_INTERVAL, MAX_INTERPOLATION_INTERVAL]`.
    pub fn interpolation_interval(&self, player_id: usize) -> f32 {
        let Some(&mean) = self.snapshot_intervals.get(player_id) else {
            return INTERPOLATION_INTERVAL;
        };
        let jitter = self.snapshot_jitter.get(player_id).copied().unwrap_or(0.0);
        (mean + jitter).clamp(MIN_INTERPOLATION_INTERVAL, MAX_INTERPOLATION_INTERVAL)
    }

    /// Transform to render for a remote player at `now`.
    ///
    /// Between two snapshots the position is interpolated linearly and the
    /// front with a normalized lerp, over the slot's adaptive jitter-buffer
    /// window. Returns `None` for the local player (prediction is
    /// authoritative) and for slots with no remote transform to show.
    pub fn interpolated_transform(
        &self,
        player_id: usize,
        now: Instant,
    ) -> Option<(Vector3, Vector3)> {
        if self.world.local_player_index() == Some(player_id) {
            return None;
        }
        self.world.get_player(player_id)?;

        let at = self.snapshot_times.get(player_id).copied().flatten()?;
        let current_position = *self.saved_positions.get(player_id)?;
        let current_front = *self.saved_fronts.get(player_id)?;
        if current_position == Vector3::zero() && current_front == Vector3::zero() {
            return None;
        }
        let previous_position = *self.previous_positions.get(player_id)?;
        let previous_front = *self.previous_fronts.get(player_id)?;

        let interval = self.interpolation_interval(player_id);
        let elapsed = now.saturating_duration_since(at).as_secs_f32();
        let alpha = (elapsed / interval).clamp(0.0, 1.0);
        let position = previous_position + (current_position - previous_position) * alpha;
        let mut front = (previous_front + (current_front - previous_front) * alpha).normalize();
        if front.length() < 0.5 {
            // Exactly opposite fronts cancel out mid-lerp; use the newest.
            front = current_front;
        }
        Some((position, front))
    }

    /// Forgets the interpolation history for a slot, so the next snapshot
    /// snaps instead of sliding from a stale or previous occupant's transform.
    fn reset_interpolation(&mut self, index: usize) {
        if let Some(previous) = self.previous_positions.get_mut(index) {
            *previous = Vector3::zero();
        }
        if let Some(previous) = self.previous_fronts.get_mut(index) {
            *previous = Vector3::zero();
        }
        if let Some(time) = self.snapshot_times.get_mut(index) {
            *time = None;
        }
        if let Some(interval) = self.snapshot_intervals.get_mut(index) {
            *interval = INTERPOLATION_INTERVAL;
        }
        if let Some(jitter) = self.snapshot_jitter.get_mut(index) {
            *jitter = 0.0;
        }
    }

    fn apply_move_object(
        &mut self,
        object_type: u8,
        state: u8,
        position: Vector3,
    ) -> CoreResult<()> {
        if let Some(ctf) = self
            .world
            .get_mode_mut()
            .and_then(|mode| mode.as_any_mut().downcast_mut::<CtfGameMode>())
        {
            match object_type {
                0 => ctf.team_mut(0).flag_pos = position,
                1 => ctf.team_mut(1).flag_pos = position,
                2 => ctf.team_mut(0).base_pos = position,
                3 => ctf.team_mut(1).base_pos = position,
                _ => {}
            }
        } else if let Some(tc) = self
            .world
            .get_mode_mut()
            .and_then(|mode| mode.as_any_mut().downcast_mut::<TcGameMode>())
        {
            if state > 2 {
                return Err(err(format!(
                    "Invalid state {state} specified for territory owner."
                )));
            }
            if let Some(territory) = tc.territory_mut(object_type as usize) {
                territory.pos = position;
                territory.owner_team_id = state as i32;
            }
        }
        Ok(())
    }

    fn apply_state_data(&mut self, state: StateData) {
        for (index, team) in state.teams.iter().enumerate() {
            self.world.set_team(
                index as i32,
                Team {
                    color: team.color,
                    name: team.name.clone(),
                },
            );
        }
        self.world.set_fog_color(state.fog_color);
        self.world
            .set_local_player_index(Some(state.player_id as usize));

        match state.mode {
            ModeState::Ctf(ctf_state) => {
                let mut mode = CtfGameMode::new();
                mode.capture_limit = ctf_state.capture_limit as i32;
                for i in 0..2 {
                    let team = mode.team_mut(i);
                    team.score = ctf_state.scores[i] as u32;
                    team.has_intel = ctf_state.has_intel[i];
                    team.carrier = ctf_state.carriers[i] as u32;
                    team.flag_pos = ctf_state.flag_pos[i];
                    team.base_pos = ctf_state.base_pos[i];
                }
                self.world.set_mode(Some(Box::new(mode)));
            }
            ModeState::Tc(territories) => {
                let mut mode = TcGameMode::new();
                for territory in territories {
                    mode.add_territory(TcTerritory {
                        pos: territory.pos,
                        owner_team_id: territory.owner as i32,
                        capturing_team_id: -1,
                        progress_base_pos: 0.0,
                        progress_rate: 0.0,
                        progress_start_time: 0.0,
                    });
                }
                self.world.set_mode(Some(Box::new(mode)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use osp_client::{GameMap, GameProperties};
    use osp_core::server_address::ProtocolVersion;

    fn world() -> World {
        let mut world = World::new(GameProperties::new(ProtocolVersion::V075));
        world.set_map(Some(GameMap::new()));
        world
    }

    #[test]
    fn creates_and_removes_players() {
        let mut sync = WorldSync::new(world());
        sync.apply(ServerPacket::StateData(StateData {
            player_id: 0,
            fog_color: IntVector3::default(),
            teams: [
                crate::server::TeamState {
                    color: IntVector3::default(),
                    name: String::new(),
                },
                crate::server::TeamState {
                    color: IntVector3::default(),
                    name: String::new(),
                },
            ],
            mode: ModeState::Tc(Vec::new()),
        }))
        .unwrap();
        sync.apply(ServerPacket::ExistingPlayer {
            player_id: 3,
            team: 0,
            weapon: 0,
            tool: ToolType::Weapon,
            kills: 2,
            color: IntVector3::make(1, 2, 3),
            name: "bob".to_owned(),
        })
        .unwrap();
        assert!(sync.world.get_player(3).is_some());
        assert_eq!(sync.world.player_persistent(3).unwrap().name, "bob");
        sync.apply(ServerPacket::PlayerLeft { player_id: 3 })
            .unwrap();
        assert!(sync.world.get_player(3).is_none());
    }

    #[test]
    fn block_action_creates_and_destroys() {
        let mut sync = WorldSync::new(world());
        sync.apply(ServerPacket::BlockAction {
            player_id: 0,
            action: 0,
            position: IntVector3::make(10, 10, 5),
        })
        .unwrap();
        sync.world.advance(0.0).unwrap();
        assert!(sync.world.map().unwrap().is_solid(10, 10, 5));
        sync.apply(ServerPacket::BlockAction {
            player_id: 0,
            action: 1,
            position: IntVector3::make(10, 10, 5),
        })
        .unwrap();
        sync.world.advance(0.0).unwrap();
        assert!(!sync.world.map().unwrap().is_solid(10, 10, 5));
    }

    #[test]
    fn state_data_switches_to_ctf() {
        let mut sync = WorldSync::new(world());
        sync.apply(ServerPacket::StateData(StateData {
            player_id: 0,
            fog_color: IntVector3::make(1, 2, 3),
            teams: [
                crate::server::TeamState {
                    color: IntVector3::make(4, 5, 6),
                    name: "blue".to_owned(),
                },
                crate::server::TeamState {
                    color: IntVector3::make(7, 8, 9),
                    name: "green".to_owned(),
                },
            ],
            mode: ModeState::Ctf(crate::server::CtfState {
                scores: [2, 3],
                capture_limit: 10,
                has_intel: [false, true],
                carriers: [0, 5],
                flag_pos: [Vector3::zero(); 2],
                base_pos: [Vector3::zero(); 2],
            }),
        }))
        .unwrap();
        assert_eq!(sync.world.get_fog_color(), IntVector3::make(1, 2, 3));
        assert_eq!(sync.world.local_player_index(), Some(0));
        let ctf = sync
            .world
            .get_mode_mut()
            .unwrap()
            .as_any_mut()
            .downcast_mut::<CtfGameMode>()
            .unwrap();
        assert_eq!(ctf.team(0).score, 2);
        assert_eq!(ctf.capture_limit, 10);
        assert!(ctf.team(1).has_intel);
    }

    fn sync_with_remote_player() -> WorldSync {
        let mut sync = WorldSync::new(world());
        sync.world.set_local_player_index(Some(0));
        sync.apply(ServerPacket::ExistingPlayer {
            player_id: 1,
            team: 0,
            weapon: 0,
            tool: ToolType::Weapon,
            kills: 0,
            color: IntVector3::default(),
            name: "remote".to_owned(),
        })
        .unwrap();
        sync
    }

    fn snapshot(player_id: u8, position: Vector3, front: Vector3) -> ServerPacket {
        ServerPacket::WorldUpdate(vec![crate::server::WorldUpdateEntry {
            player_id,
            position,
            front,
        }])
    }

    #[test]
    fn interpolates_between_remote_snapshots() {
        use std::time::Duration;

        let mut sync = sync_with_remote_player();
        let t0 = Instant::now();
        let first = Vector3::make(10.0, 0.0, 60.0);
        let second = Vector3::make(20.0, 0.0, 60.0);
        sync.apply_at(snapshot(1, first, Vector3::make(1.0, 0.0, 0.0)), t0)
            .unwrap();
        let t1 = t0 + Duration::from_millis(5);
        sync.apply_at(snapshot(1, second, Vector3::make(0.0, 1.0, 0.0)), t1)
            .unwrap();

        // Alpha 0: still on the previous snapshot.
        let (position, front) = sync.interpolated_transform(1, t1).unwrap();
        assert!((position - first).length() < 1e-4, "{position:?}");
        assert!((front - Vector3::make(1.0, 0.0, 0.0)).length() < 1e-4);

        // Alpha 0.5: halfway, with a normalized front.
        let half = t1 + Duration::from_secs_f32(INTERPOLATION_INTERVAL * 0.5);
        let (position, front) = sync.interpolated_transform(1, half).unwrap();
        assert!((position - Vector3::make(15.0, 0.0, 60.0)).length() < 1e-3);
        assert!((front.length() - 1.0).abs() < 1e-5);
        assert!((front.x - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-3);
        assert!((front.y - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-3);

        // Alpha 1 (and clamped afterwards): the newest snapshot.
        for t in [
            t1 + Duration::from_secs_f32(INTERPOLATION_INTERVAL),
            t1 + Duration::from_secs(10),
        ] {
            let (position, front) = sync.interpolated_transform(1, t).unwrap();
            assert!((position - second).length() < 1e-4, "{position:?}");
            assert!((front - Vector3::make(0.0, 1.0, 0.0)).length() < 1e-4);
        }
    }

    #[test]
    fn large_jumps_snap_instead_of_sliding() {
        use std::time::Duration;

        let mut sync = sync_with_remote_player();
        let t0 = Instant::now();
        sync.apply_at(
            snapshot(
                1,
                Vector3::make(10.0, 10.0, 60.0),
                Vector3::make(1.0, 0.0, 0.0),
            ),
            t0,
        )
        .unwrap();
        let t1 = t0 + Duration::from_millis(5);
        let teleported = Vector3::make(200.0, 200.0, 60.0);
        sync.apply_at(snapshot(1, teleported, Vector3::make(1.0, 0.0, 0.0)), t1)
            .unwrap();

        let (position, _) = sync.interpolated_transform(1, t1).unwrap();
        assert!((position - teleported).length() < 1e-4, "{position:?}");
        let (position, _) = sync
            .interpolated_transform(
                1,
                t1 + Duration::from_secs_f32(INTERPOLATION_INTERVAL * 0.5),
            )
            .unwrap();
        assert!((position - teleported).length() < 1e-4, "{position:?}");
    }

    #[test]
    fn local_and_missing_players_have_no_render_transform() {
        let mut sync = sync_with_remote_player();
        let now = Instant::now();
        sync.apply_at(
            snapshot(
                0,
                Vector3::make(1.0, 2.0, 3.0),
                Vector3::make(1.0, 0.0, 0.0),
            ),
            now,
        )
        .unwrap();
        sync.apply_at(
            snapshot(
                1,
                Vector3::make(10.0, 0.0, 60.0),
                Vector3::make(1.0, 0.0, 0.0),
            ),
            now,
        )
        .unwrap();
        assert!(sync.interpolated_transform(0, now).is_none());
        assert!(sync.interpolated_transform(9, now).is_none());
    }

    #[test]
    fn adaptive_interval_expands_for_slower_snapshots() {
        use std::time::Duration;

        let mut sync = sync_with_remote_player();
        assert!((sync.interpolation_interval(1) - INTERPOLATION_INTERVAL).abs() < 1e-6);

        let mut now = Instant::now();
        for step in 0..8 {
            let pos = Vector3::make(10.0 + step as f32, 0.0, 60.0);
            sync.apply_at(snapshot(1, pos, Vector3::make(1.0, 0.0, 0.0)), now)
                .unwrap();
            now += Duration::from_millis(50);
        }

        let interval = sync.interpolation_interval(1);
        assert!(
            interval > INTERPOLATION_INTERVAL * 2.0,
            "expected adaptive window to grow for 20 Hz updates, got {interval}"
        );
        assert!(
            interval <= MAX_INTERPOLATION_INTERVAL,
            "expected adaptive window to stay bounded, got {interval}"
        );
    }

    #[test]
    fn adaptive_interval_clamps_long_pauses_and_resets() {
        use std::time::Duration;

        let mut sync = sync_with_remote_player();
        let t0 = Instant::now();
        sync.apply_at(
            snapshot(1, Vector3::make(10.0, 0.0, 60.0), Vector3::make(1.0, 0.0, 0.0)),
            t0,
        )
        .unwrap();
        let t1 = t0 + Duration::from_secs(30);
        sync.apply_at(
            snapshot(1, Vector3::make(11.0, 0.0, 60.0), Vector3::make(1.0, 0.0, 0.0)),
            t1,
        )
        .unwrap();
        assert!(sync.interpolation_interval(1) <= MAX_INTERPOLATION_INTERVAL);

        sync.reset_interpolation(1);
        assert!((sync.interpolation_interval(1) - INTERPOLATION_INTERVAL).abs() < 1e-6);
    }
}
