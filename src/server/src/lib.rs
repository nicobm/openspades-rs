//! Local, in-process server for testing the port without sockets.
//!
//! The server owns an authoritative [`World`] and a set of simple bots. It
//! emits the same `ServerPacket` values a real AoS server would send, so the
//! client path (`WorldSync`) can be exercised end to end.

use osp_client::game_mode::CtfGameMode;
use osp_client::physics::WeaponType;
use osp_client::{
    GameMap, GameProperties, Player, Team, ToolType, World,
};
use osp_core::error::{CoreError, CoreResult};
use osp_core::math::{IntVector3, Vector3};
use osp_core::server_address::ProtocolVersion;
use osp_net::server::{CtfState, ModeState, ServerPacket, StateData, TeamState, WorldUpdateEntry};

#[path = "../bots/mod.rs"]
pub mod bots;

use bots::{Bot, BOT_NAMES};

mod local_match;
pub use local_match::LocalMatch;

pub struct LocalServer {
    world: World,
    bots: Vec<Bot>,
    next_player_id: i32,
    capture_limit: i32,
    name_counter: usize,
}

impl LocalServer {
    /// Creates a CTF match on the given map.
    pub fn new(map: GameMap) -> Self {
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

        let mut ctf = CtfGameMode::new();
        ctf.capture_limit = 10;
        world.set_mode(Some(Box::new(ctf)));

        Self {
            world,
            bots: Vec::new(),
            next_player_id: 0,
            capture_limit: 10,
            name_counter: 0,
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
    pub fn spawn_player(
        &mut self,
        team: i32,
        weapon: WeaponType,
        name: &str,
    ) -> CoreResult<i32> {
        let player_id = self.next_player_id;
        self.next_player_id += 1;

        let (x, y) = spawn_position(player_id);
        let ground = ground_height(&self.world, x, y);
        let position = Vector3::make(x as f32 + 0.5, y as f32 + 0.5, ground as f32 + 1.0);

        let color = self.world.get_team(team).color;
        let mut player = Player::new(&self.world, player_id, weapon, team, position, color)?;
        player.set_tool(&mut self.world, ToolType::Weapon)?;
        self.world
            .set_player(player_id as usize, Some(player))?;

        if let Some(persistent) = self.world.player_persistent_mut(player_id as usize) {
            persistent.name = name.to_owned();
        }
        Ok(player_id)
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
                CoreError::new(
                    "RuntimeError",
                    format!("player {player_id} does not exist"),
                )
            })?;
        Ok(())
    }

    pub fn spawn_default_bots(&mut self, count: usize) -> CoreResult<()> {
        for i in 0..count {
            self.add_bot((i % 2) as i32)?;
        }
        Ok(())
    }

    /// Advances bots and the authoritative world by `dt` seconds.
    pub fn advance(&mut self, dt: f32) -> CoreResult<()> {
        for bot in &mut self.bots {
            bot.update(dt);
            let index = bot.player_id() as usize;
            let yaw = bot.yaw();
            let input = bot.input();
            let weapon_input = bot.weapon_input();
            self.world.with_player_mut(index, |player, _world| {
                player.set_orientation(Vector3::make(yaw.cos(), yaw.sin(), 0.0));
                let _ = player.set_input(_world, input);
                let _ = player.set_weapon_input(_world, weapon_input);
            });
        }
        self.world.advance(dt)
    }

    /// Packets a client needs when it first joins.
    pub fn initial_packets(&self) -> Vec<ServerPacket> {
        let mut packets = vec![ServerPacket::StateData(self.state_data())];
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

    /// Per-tick update packet.
    pub fn snapshot(&self) -> Vec<ServerPacket> {
        vec![ServerPacket::WorldUpdate(self.world_update())]
    }

    fn world_update(&self) -> Vec<WorldUpdateEntry> {
        let mut entries = Vec::new();
        for index in 0..self.next_player_id as usize {
            if let Some(player) = self.world.get_player(index) {
                entries.push(WorldUpdateEntry {
                    player_id: index as u8,
                    position: player.position(),
                    front: player.front(),
                });
            }
        }
        entries
    }

    fn state_data(&self) -> StateData {
        let team = |index: i32| {
            let t = self.world.get_team(index);
            TeamState {
                color: t.color,
                name: t.name.clone(),
            }
        };
        let ctf = self
            .world
            .get_mode()
            .and_then(|mode| mode.as_any().downcast_ref::<CtfGameMode>())
            .map(|mode| CtfState {
                scores: [mode.team(0).score as u8, mode.team(1).score as u8],
                capture_limit: self.capture_limit as u8,
                has_intel: [mode.team(0).has_intel, mode.team(1).has_intel],
                carriers: [mode.team(0).carrier as u8, mode.team(1).carrier as u8],
                flag_pos: [mode.team(0).flag_pos, mode.team(1).flag_pos],
                base_pos: [mode.team(0).base_pos, mode.team(1).base_pos],
            })
            .unwrap_or(CtfState {
                scores: [0, 0],
                capture_limit: self.capture_limit as u8,
                has_intel: [false, false],
                carriers: [0, 0],
                flag_pos: [Vector3::zero(); 2],
                base_pos: [Vector3::zero(); 2],
            });
        StateData {
            player_id: 0,
            fog_color: self.world.get_fog_color(),
            teams: [team(0), team(1)],
            mode: ModeState::Ctf(ctf),
        }
    }
}

fn spawn_position(player_id: i32) -> (i32, i32) {
    let angle = player_id as f32 * 1.7;
    let radius = 12.0 + (player_id % 5) as f32 * 6.0;
    (
        (256.0 + angle.cos() * radius) as i32,
        (256.0 + angle.sin() * radius) as i32,
    )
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
    /// Applies a client packet to the authoritative world (local loopback).
    pub fn apply_client_packet(&mut self, packet: &ServerPacket) -> CoreResult<()> {
        // Only the movement/action subset is meaningful for bots/tests.
        match packet {
            ServerPacket::BlockAction {
                player_id,
                action,
                position,
            } => {
                let color = self
                    .world
                    .get_player(*player_id as usize)
                    .map(|p| p.block_color())
                    .unwrap_or_default();
                if *action == 0 {
                    self.world.create_block(*position, color);
                } else {
                    self.world.destroy_block(&[*position])?;
                }
            }
            _ => {
                return Err(CoreError::new(
                    "RuntimeError",
                    "Unsupported client packet for the local server",
                ))
            }
        }
        Ok(())
    }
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
            assert!(player.position().z >= 1.0);
            assert_eq!(player.team_id(), (id % 2) as i32);
        }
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
        let id = server
            .spawn_player(0, WeaponType::Rifle, "Player")
            .unwrap();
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
        assert!(packets.iter().any(|p| matches!(p, ServerPacket::CreatePlayer { .. })));
        assert!(packets.iter().any(|p| matches!(p, ServerPacket::WorldUpdate(_))));
    }
}
