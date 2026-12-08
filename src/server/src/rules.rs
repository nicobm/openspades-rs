//! Authoritative CTF/TC round rules for the in-process server.
//!
//! [`MatchRules`] owns the round-level state that the vanilla server keeps
//! next to the world: capture limits, intel and territory progress, the
//! respawn queue and the packets produced by the last tick. The concrete game
//! mode objects stored in [`World`] remain the source of truth for scores and
//! ownership; this module reads and mutates them through their downcast
//! interfaces.
//!
//! The rules are deliberately small and deterministic. Bots are objective
//! aware (see `bots`), but the rules themselves only look at player positions
//! and teams, so tests can drive every transition by moving a player.

use std::collections::BTreeMap;

use osp_client::game_mode::{CtfGameMode, TcGameMode};
use osp_client::physics::{HurtType, KillType, TC_CAPTURE_DISTANCE, TC_CAPTURE_RATE};
use osp_client::{GameModeType, ToolType, World};
use osp_core::math::Vector3;
use osp_net::server::ServerPacket;

/// Distance at which a player picks up or returns a dropped intel.
pub const INTEL_PICKUP_DISTANCE: f32 = 2.5;
/// Distance at which a carrier captures the intel at its own base.
pub const INTEL_CAPTURE_DISTANCE: f32 = 3.0;
/// Default respawn delay, in seconds (the vanilla server value).
pub const DEFAULT_RESPAWN_DELAY: f32 = 5.0;
/// Default CTF capture limit.
pub const DEFAULT_CTF_CAPTURE_LIMIT: i32 = 10;
/// Default TC capture limit.
pub const DEFAULT_TC_CAPTURE_LIMIT: i32 = 5;

/// A kill reported by the world listener during the last `World::advance`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KillEvent {
    pub victim: i32,
    pub killer: i32,
    pub kill_type: KillType,
}

/// Round rules for one local match.
pub struct MatchRules {
    mode: GameModeType,
    capture_limit: i32,
    respawn_delay: f32,
    spawn_positions: [Vector3; 2],
    /// Packets produced by [`MatchRules::advance`], drained by the server
    /// snapshot.
    pending: Vec<ServerPacket>,
    /// Set when scores, ownership or intel state changed and a `StateData`
    /// refresh is needed.
    state_dirty: bool,
    /// `(player_id, respawn_deadline)` sorted by insertion order.
    respawns: Vec<(i32, f32)>,
    /// Last known alive state per player, used to detect deaths.
    known_alive: BTreeMap<i32, bool>,
    /// Number of territories captured by each team this round.
    tc_captures: [u32; 2],
    last_winner: Option<i32>,
    round: u32,
}

impl MatchRules {
    pub fn new(mode: GameModeType, capture_limit: i32) -> Self {
        Self {
            mode,
            capture_limit,
            respawn_delay: DEFAULT_RESPAWN_DELAY,
            spawn_positions: [Vector3::zero(); 2],
            pending: Vec::new(),
            state_dirty: false,
            respawns: Vec::new(),
            known_alive: BTreeMap::new(),
            tc_captures: [0; 2],
            last_winner: None,
            round: 0,
        }
    }

    pub fn mode(&self) -> GameModeType {
        self.mode
    }

    pub fn capture_limit(&self) -> i32 {
        self.capture_limit
    }

    pub fn set_capture_limit(&mut self, limit: i32) {
        self.capture_limit = limit;
    }

    pub fn respawn_delay(&self) -> f32 {
        self.respawn_delay
    }

    pub fn set_respawn_delay(&mut self, delay: f32) {
        self.respawn_delay = delay.max(0.0);
    }

    /// The respawn point used for each team. The server fills these from the
    /// terrain height when the match is created.
    pub fn set_spawn_positions(&mut self, positions: [Vector3; 2]) {
        self.spawn_positions = positions;
    }

    pub fn spawn_position(&self, team: i32) -> Vector3 {
        self.spawn_positions
            .get(team as usize)
            .copied()
            .unwrap_or_else(Vector3::zero)
    }

    pub fn last_winner(&self) -> Option<i32> {
        self.last_winner
    }

    pub fn round(&self) -> u32 {
        self.round
    }

    pub fn tc_captures(&self) -> [u32; 2] {
        self.tc_captures
    }

    /// Drains the packets produced since the previous snapshot.
    pub fn take_pending(&mut self) -> Vec<ServerPacket> {
        std::mem::take(&mut self.pending)
    }

    /// Returns and clears the "state changed" flag.
    pub fn take_state_dirty(&mut self) -> bool {
        std::mem::take(&mut self.state_dirty)
    }

    pub fn mark_state_dirty(&mut self) {
        self.state_dirty = true;
    }

    /// Advances the round by `dt` seconds. `kills` contains the kills reported
    /// by the world listener during the matching `World::advance`.
    pub fn advance(&mut self, world: &mut World, dt: f32, kills: &[KillEvent]) {
        self.update_deaths(world, kills);
        match self.mode {
            GameModeType::Ctf => self.update_ctf(world),
            GameModeType::Tc => self.update_tc(world, dt),
        }
        self.update_respawns(world);
    }

    /// Handles an intel drop and removes any respawn entry for a player that
    /// left the match.
    pub fn on_player_disconnected(&mut self, world: &mut World, player_id: i32) {
        self.drop_intel(world, player_id);
        self.known_alive.remove(&player_id);
        self.respawns.retain(|(id, _)| *id != player_id);
        self.pending.push(ServerPacket::PlayerLeft {
            player_id: player_id as u8,
        });
    }

    /// Resets scores/intel (CTF) or territory ownership (TC) for a new round.
    pub fn reset_round(&mut self, world: &mut World) {
        match self.mode {
            GameModeType::Ctf => {
                if let Some(ctf) = ctf_mode_mut(world) {
                    reset_ctf(ctf);
                }
            }
            GameModeType::Tc => {
                if let Some(tc) = tc_mode_mut(world) {
                    reset_tc(tc);
                }
                self.tc_captures = [0; 2];
            }
        }
        self.round = self.round.saturating_add(1);
        self.state_dirty = true;
    }

    // -- CTF ---------------------------------------------------------------

    fn update_ctf(&mut self, world: &mut World) {
        let players = alive_players(world);
        if players.is_empty() {
            return;
        }

        let mut events = Vec::new();

        if let Some(ctf) = ctf_mode_mut(world) {
            for (player_id, team, position) in &players {
                let team = *team as usize;
                let player_id = *player_id as u32;

                // A carrier that reaches its own base scores.
                if ctf.team(team).has_intel && ctf.team(team).carrier == player_id {
                    let base = ctf.team(team).base_pos;
                    if distance(*position, base) <= INTEL_CAPTURE_DISTANCE {
                        let score = ctf.team(team).score + 1;
                        ctf.team_mut(team).score = score;
                        let winning = self.capture_limit > 0 && score >= self.capture_limit as u32;
                        events.push(ServerPacket::IntelCapture {
                            player_id: player_id as u8,
                            winning,
                        });
                        ctf.team_mut(team).has_intel = false;
                        ctf.team_mut(team).carrier = 0;
                        let enemy = 1 - team;
                        let enemy_base = ctf.team(enemy).base_pos;
                        ctf.team_mut(enemy).flag_pos = enemy_base;

                        if winning {
                            reset_ctf(ctf);
                            self.last_winner = Some(team as i32);
                            self.round = self.round.saturating_add(1);
                        }
                        self.state_dirty = true;
                        continue;
                    }

                    // Keep the carried flag position in sync for clients that
                    // render the dropped/carried marker.
                    let enemy = 1 - team;
                    ctf.team_mut(enemy).flag_pos = *position;
                    continue;
                }

                let enemy = 1 - team;

                // Pick up the enemy intel when it is at its base or dropped.
                if !ctf.team(team).has_intel {
                    let enemy_flag = ctf.team(enemy).flag_pos;
                    if distance(*position, enemy_flag) <= INTEL_PICKUP_DISTANCE {
                        ctf.team_mut(team).has_intel = true;
                        ctf.team_mut(team).carrier = player_id;
                        events.push(ServerPacket::IntelPickup {
                            player_id: player_id as u8,
                        });
                        self.state_dirty = true;
                        continue;
                    }
                }

                // A player touching their own *dropped* flag returns it.
                let own_flag = ctf.team(team).flag_pos;
                let own_base = ctf.team(team).base_pos;
                if !ctf.team(enemy).has_intel
                    && own_flag != own_base
                    && distance(*position, own_flag) <= INTEL_PICKUP_DISTANCE
                {
                    ctf.team_mut(team).flag_pos = own_base;
                    events.push(ServerPacket::MoveObject {
                        object_type: team as u8,
                        state: 0,
                        position: own_base,
                    });
                    self.state_dirty = true;
                }
            }
        }

        self.pending.extend(events);
    }

    // -- TC ----------------------------------------------------------------

    fn update_tc(&mut self, world: &mut World, dt: f32) {
        let players = alive_players(world);
        let now = world.get_time();
        let mut events = Vec::new();
        let mut won = false;

        if let Some(tc) = tc_mode_mut(world) {
            let territory_count = tc.num_territories();
            for index in 0..territory_count {
                let Some(snapshot) = tc.territory(index).copied() else {
                    continue;
                };
                let mut territory = snapshot;

                let mut counts = [0i32; 2];
                for (_, team, position) in &players {
                    if distance(*position, territory.pos) <= TC_CAPTURE_DISTANCE {
                        counts[*team as usize] += 1;
                    }
                }

                let attacking = attacking_team(&territory, counts);
                // `progress_base_pos` is the progress at `progress_start_time`
                // and this function refreshes both every tick, so the stored
                // base is the value to advance from. (`get_progress` is the
                // client-side prediction between packets.)
                let current = territory.progress_base_pos;
                let (progress, rate) = match attacking {
                    Some((_team, margin)) => (
                        (current + margin as f32 * TC_CAPTURE_RATE * dt).clamp(0.0, 1.0),
                        margin,
                    ),
                    None if current > 0.0 => ((current - TC_CAPTURE_RATE * dt).max(0.0), -1),
                    None => (0.0, 0),
                };

                territory.progress_base_pos = progress;
                territory.progress_rate = rate as f32 * TC_CAPTURE_RATE;
                territory.progress_start_time = now;
                if let Some((team, _)) = attacking {
                    territory.capturing_team_id = team as i32;
                } else if progress <= 0.0 {
                    territory.capturing_team_id = -1;
                }

                if progress >= 1.0 {
                    if let Some((team, _)) = attacking {
                        territory.owner_team_id = team as i32;
                        territory.capturing_team_id = -1;
                        territory.progress_base_pos = 0.0;
                        territory.progress_rate = 0.0;
                        territory.progress_start_time = 0.0;
                        self.tc_captures[team] += 1;

                        let all_owned = (0..territory_count).all(|other| {
                            other == index
                                || tc
                                    .territory(other)
                                    .map(|t| t.owner_team_id == team as i32)
                                    .unwrap_or(false)
                        });
                        let winning = all_owned
                            || (self.capture_limit > 0
                                && self.tc_captures[team] as i32 >= self.capture_limit);
                        events.push(ServerPacket::TerritoryCapture {
                            territory_id: index as u8,
                            winning,
                            state: team as u8,
                        });
                        self.state_dirty = true;
                        if winning {
                            self.last_winner = Some(team as i32);
                            self.round = self.round.saturating_add(1);
                            won = true;
                        }
                    }
                } else if attacking.is_some() || progress > 0.0 {
                    events.push(ServerPacket::ProgressBar {
                        territory_id: index as u8,
                        capturing_team: territory.capturing_team_id.max(0) as u8,
                        rate: rate.clamp(i8::MIN as i32, i8::MAX as i32) as i8,
                        progress,
                    });
                }

                if let Some(slot) = tc.territory_mut(index) {
                    *slot = territory;
                }
                if won {
                    break;
                }
            }

            if won {
                reset_tc(tc);
                self.tc_captures = [0; 2];
            }
        }

        self.pending.extend(events);
    }

    // -- respawns ----------------------------------------------------------

    fn update_deaths(&mut self, world: &mut World, kills: &[KillEvent]) {
        let now = world.get_time();
        let mut seen = Vec::new();
        let mut deaths = Vec::new();

        for index in 0..world.num_player_slots() {
            let Some(player) = world.get_player(index) else {
                continue;
            };
            let id = index as i32;
            let alive = player.is_alive();
            let previous = self.known_alive.insert(id, alive);
            seen.push(id);
            if !alive && previous != Some(false) {
                let (killer, kill_type) = kills
                    .iter()
                    .find(|kill| kill.victim == id)
                    .map(|kill| (kill.killer, kill.kill_type))
                    .unwrap_or((id, KillType::Fall));
                deaths.push((id, killer, kill_type));
            }
        }
        self.known_alive.retain(|id, _| seen.contains(id));

        for (victim, killer, kill_type) in deaths {
            self.drop_intel(world, victim);
            self.respawns.retain(|(id, _)| *id != victim);
            self.respawns.push((victim, now + self.respawn_delay));
            self.pending.push(ServerPacket::KillAction {
                victim: victim as u8,
                killer: killer.max(0) as u8,
                kill_type: kill_type as u8,
                respawn_time: self.respawn_delay.ceil() as u8,
            });
        }
    }

    fn update_respawns(&mut self, world: &mut World) {
        let now = world.get_time();
        let mut due = Vec::new();
        self.respawns.retain(|(id, deadline)| {
            if now >= *deadline {
                due.push(*id);
                false
            } else {
                true
            }
        });
        due.sort_unstable();

        for player_id in due {
            let Some(team) = world
                .get_player(player_id as usize)
                .map(|player| player.team_id())
            else {
                continue;
            };
            let spawn = self.spawn_position(team);
            let forward = {
                let dx = 256.0 - spawn.x;
                let dy = 256.0 - spawn.y;
                let length = (dx * dx + dy * dy).sqrt();
                if length > f32::EPSILON {
                    Vector3::make(dx / length, dy / length, 0.0)
                } else {
                    Vector3::make(1.0, 0.0, 0.0)
                }
            };
            let respawned = world
                .with_player_mut(player_id as usize, |player, world| {
                    player.set_position(spawn);
                    player.set_velocity(Vector3::zero());
                    player.set_orientation(forward);
                    player.set_hp(world, 100, HurtType::Fall, Vector3::zero());
                    player.restock(world);
                    let _ = player.set_tool(world, ToolType::Weapon);
                })
                .is_some();
            if !respawned {
                continue;
            }
            let Some(player) = world.get_player(player_id as usize) else {
                continue;
            };
            let name = world
                .player_persistent(player_id as usize)
                .map(|persistent| persistent.name.clone())
                .unwrap_or_default();
            self.pending.push(ServerPacket::CreatePlayer {
                player_id: player_id as u8,
                weapon: player.weapon_type() as u8,
                team: player.team_id() as u8,
                position: player.position(),
                name,
            });
        }
    }

    /// Drops the intel carried by `player_id`, if any.
    fn drop_intel(&mut self, world: &mut World, player_id: i32) {
        let Some(position) = world
            .get_player(player_id as usize)
            .map(|player| player.position())
        else {
            return;
        };
        let Some(team) = world
            .get_player(player_id as usize)
            .map(|player| player.team_id())
        else {
            return;
        };
        if !(0..2).contains(&team) {
            return;
        }
        let team = team as usize;
        let dropped = ctf_mode_mut(world)
            .map(|ctf| {
                if ctf.team(team).has_intel && ctf.team(team).carrier == player_id as u32 {
                    ctf.team_mut(team).has_intel = false;
                    ctf.team_mut(team).carrier = 0;
                    ctf.team_mut(1 - team).flag_pos = position;
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if dropped {
            self.pending.push(ServerPacket::IntelDrop {
                player_id: player_id as u8,
                position,
            });
            self.state_dirty = true;
        }
    }
}

/// Chooses the team currently attacking a territory and its margin over the
/// defenders. A neutral territory is contested by whichever team has more
/// players in range; an owned territory can only be taken by the other team.
fn attacking_team(
    territory: &osp_client::game_mode::TcTerritory,
    counts: [i32; 2],
) -> Option<(usize, i32)> {
    if (0..2).contains(&territory.owner_team_id) {
        let owner = territory.owner_team_id as usize;
        let enemy = 1 - owner;
        if counts[enemy] > counts[owner] {
            return Some((enemy, counts[enemy] - counts[owner]));
        }
        None
    } else if counts[0] > counts[1] {
        Some((0, counts[0] - counts[1]))
    } else if counts[1] > counts[0] {
        Some((1, counts[1] - counts[0]))
    } else {
        None
    }
}

fn alive_players(world: &World) -> Vec<(i32, i32, Vector3)> {
    let mut players = Vec::new();
    for index in 0..world.num_player_slots() {
        if let Some(player) = world.get_player(index) {
            let team = player.team_id();
            if player.is_alive() && (0..2).contains(&team) {
                players.push((index as i32, team, player.position()));
            }
        }
    }
    players
}

fn ctf_mode_mut(world: &mut World) -> Option<&mut CtfGameMode> {
    world
        .get_mode_mut()
        .and_then(|mode| mode.as_any_mut().downcast_mut::<CtfGameMode>())
}

fn tc_mode_mut(world: &mut World) -> Option<&mut TcGameMode> {
    world
        .get_mode_mut()
        .and_then(|mode| mode.as_any_mut().downcast_mut::<TcGameMode>())
}

fn reset_ctf(ctf: &mut CtfGameMode) {
    ctf.reset_team_score_and_intel_holding_status();
    for index in 0..2 {
        let base = ctf.team(index).base_pos;
        let team = ctf.team_mut(index);
        team.carrier = 0;
        team.flag_pos = base;
    }
}

fn reset_tc(tc: &mut TcGameMode) {
    for index in 0..tc.num_territories() {
        if let Some(territory) = tc.territory_mut(index) {
            territory.owner_team_id = 2;
            territory.capturing_team_id = -1;
            territory.progress_base_pos = 0.0;
            territory.progress_rate = 0.0;
            territory.progress_start_time = 0.0;
        }
    }
}

fn distance(a: Vector3, b: Vector3) -> f32 {
    // Objectives are captured by horizontal proximity; the player origin sits
    // 2.25 units above the ground, and terraced maps make a full 3D test
    // unnecessarily strict.
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    (dx * dx + dy * dy).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attacking_team_prefers_owner_opponents() {
        let mut territory = osp_client::game_mode::TcTerritory::default();
        territory.owner_team_id = 0;
        assert_eq!(attacking_team(&territory, [4, 2]), None);
        assert_eq!(attacking_team(&territory, [1, 3]), Some((1, 2)));

        territory.owner_team_id = 2;
        assert_eq!(attacking_team(&territory, [2, 1]), Some((0, 1)));
        assert_eq!(attacking_team(&territory, [1, 1]), None);
    }
}
