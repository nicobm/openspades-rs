//! Local match: authoritative server plus the client-side world it drives.
//!
//! No sockets are involved. The app feeds the local player's input into the
//! server, advances the server, applies its `ServerPacket` snapshots to the
//! client `WorldSync`, and renders the client world.

use osp_client::{GameMap, PlayerInput, WeaponInput, World};
use osp_core::error::CoreResult;
use osp_net::WorldSync;

use crate::LocalServer;

pub struct LocalMatch {
    server: LocalServer,
    client: WorldSync,
    local_player_id: i32,
}

impl LocalMatch {
    /// Creates a procedural match with one human player and ten bots.
    pub fn new() -> CoreResult<Self> {
        Self::new_with_bots(10)
    }

    /// Creates a procedural match with the requested number of bots.
    pub fn new_with_bots(bot_count: usize) -> CoreResult<Self> {
        Self::new_with_maps(GameMap::procedural_small(), GameMap::procedural_small(), bot_count)
    }

    /// Creates a procedural match whose human player joins with the chosen
    /// team, weapon and display name.
    pub fn new_with_options(
        bot_count: usize,
        team: i32,
        weapon: osp_client::WeaponType,
        name: &str,
    ) -> CoreResult<Self> {
        Self::new_with_maps_and_options(
            GameMap::procedural_small(),
            GameMap::procedural_small(),
            bot_count,
            team,
            weapon,
            name,
        )
    }

    /// Creates a match with explicit maps (useful for tests) and bot count.
    pub fn new_with_maps(
        server_map: GameMap,
        client_map: GameMap,
        bot_count: usize,
    ) -> CoreResult<Self> {
        Self::new_with_maps_and_options(
            server_map,
            client_map,
            bot_count,
            0,
            osp_client::WeaponType::Rifle,
            "Player",
        )
    }

    /// Creates a match with explicit maps and a human player that joins with
    /// the chosen team, weapon and display name.
    pub fn new_with_maps_and_options(
        server_map: GameMap,
        client_map: GameMap,
        bot_count: usize,
        team: i32,
        weapon: osp_client::WeaponType,
        name: &str,
    ) -> CoreResult<Self> {
        let mut server = LocalServer::new(server_map);
        let local_player_id = server.spawn_player(team, weapon, name)?;
        server
            .world_mut()
            .set_local_player_index(Some(local_player_id as usize));
        server.spawn_default_bots(bot_count)?;

        let mut client_world = World::new(server.world().game_properties().clone());
        client_world.set_map(Some(client_map));
        let mut client = WorldSync::new(client_world);
        for packet in server.initial_packets() {
            client.apply(packet)?;
        }
        sync_local_player(&server, &mut client, local_player_id);

        Ok(Self {
            server,
            client,
            local_player_id,
        })
    }

    pub fn server(&self) -> &LocalServer {
        &self.server
    }

    pub fn server_mut(&mut self) -> &mut LocalServer {
        &mut self.server
    }

    pub fn client_world(&self) -> &World {
        &self.client.world
    }

    pub fn client_world_mut(&mut self) -> &mut World {
        &mut self.client.world
    }

    pub fn local_player_id(&self) -> i32 {
        self.local_player_id
    }

    /// Sends the local player's input to the authoritative server.
    pub fn set_input(&mut self, input: PlayerInput, weapon_input: WeaponInput) -> CoreResult<()> {
        self.server
            .set_player_input(self.local_player_id, input, weapon_input)
    }

    /// Changes the local player's tool on the authoritative server.
    pub fn set_tool(&mut self, tool: osp_client::ToolType) -> CoreResult<()> {
        self.server
            .world_mut()
            .with_player_mut(self.local_player_id as usize, |player, world| {
                player.set_tool(world, tool)
            })
            .ok_or_else(|| {
                osp_core::CoreError::new("RuntimeError", "local player does not exist")
            })??;
        Ok(())
    }

    /// Sets the local player's held block color on the authoritative server.
    pub fn set_block_color(&mut self, color: osp_core::math::IntVector3) {
        let _ = self
            .server
            .world_mut()
            .with_player_mut(self.local_player_id as usize, |player, _| {
                player.set_held_block_color(color);
            });
    }

    /// Starts a reload for the local player on the authoritative server.
    pub fn reload(&mut self) -> CoreResult<()> {
        self.server
            .world_mut()
            .with_player_mut(self.local_player_id as usize, |player, world| {
                player.reload(world)
            })
            .ok_or_else(|| {
                osp_core::CoreError::new("RuntimeError", "local player does not exist")
            })?;
        Ok(())
    }

    /// Advances the server and applies its snapshots to the client.
    pub fn advance(&mut self, dt: f32) -> CoreResult<()> {
        self.server.advance(dt)?;
        for packet in self.server.snapshot() {
            self.client.apply(packet)?;
        }
        sync_local_player(&self.server, &mut self.client, self.local_player_id);
        Ok(())
    }

    pub fn local_player(&self) -> Option<&osp_client::Player> {
        self.server
            .world()
            .get_player(self.local_player_id as usize)
    }

    pub fn local_eye(&self) -> Option<osp_core::math::Vector3> {
        self.local_player().map(|player| player.eye())
    }

    pub fn local_front(&self) -> Option<osp_core::math::Vector3> {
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

    pub fn local_tool(&self) -> Option<osp_client::ToolType> {
        self.local_player().map(|player| player.tool())
    }

    pub fn local_player_position(&self) -> Option<osp_core::math::Vector3> {
        self.client
            .world
            .get_player(self.local_player_id as usize)
            .map(|player| player.position())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use osp_client::ToolType;
    use osp_core::math::Vector3;

    #[test]
    fn local_player_can_place_a_block_with_the_block_tool() {
        let mut game = LocalMatch::new_with_maps(GameMap::new(), GameMap::new(), 0).unwrap();
        let id = game.local_player_id() as usize;
        game.set_tool(ToolType::Block).unwrap();
        game.server_mut()
            .world_mut()
            .with_player_mut(id, |player, _| {
                player.set_position(Vector3::make(64.5, 64.5, 3.0));
                player.set_orientation(Vector3::make(0.6, 0.0, -0.8));
            });
        for _ in 0..3 {
            game.advance(1.0 / 60.0).unwrap();
        }
        let cursor = {
            let player = game.server().world().get_player(id).unwrap();
            assert!(player.is_block_cursor_active(), "block cursor is not active");
            player.block_cursor_pos()
        };
        game.set_input(
            PlayerInput::default(),
            WeaponInput {
                primary: true,
                secondary: false,
            },
        )
        .unwrap();
        game.advance(1.0 / 60.0).unwrap();
        game.advance(1.0 / 60.0).unwrap();
        assert!(
            game.server()
                .world()
                .map()
                .unwrap()
                .is_solid(cursor.x, cursor.y, cursor.z),
            "the block was not created at {cursor:?}"
        );
        assert!(game.local_blocks().unwrap() < 50, "block stock did not decrease");
    }

    #[test]
    fn local_match_moves_the_human_player() {
        let mut game = LocalMatch::new_with_maps(GameMap::new(), GameMap::new(), 2).unwrap();
        let before = game.local_player_position().unwrap();
        game.set_input(
            PlayerInput {
                move_forward: true,
                sprint: true,
                ..Default::default()
            },
            WeaponInput::default(),
        )
        .unwrap();
        game.advance(1.0).unwrap();
        let after = game.local_player_position().unwrap();
        assert_ne!(before, after);
    }

    #[test]
    fn local_match_runs_for_several_seconds() {
        let mut game = LocalMatch::new_with_maps(GameMap::new(), GameMap::new(), 4).unwrap();
        for _ in 0..300 {
            game.advance(1.0 / 60.0).unwrap();
        }
        for id in 0..=4 {
            let player = game.client_world().get_player(id).unwrap();
            assert!(player.position().x.is_finite());
            assert!(player.position().y.is_finite());
            assert!(player.position().z.is_finite());
        }
    }

    #[test]
    fn local_player_tool_and_reload_are_forwarded() {
        let mut game = LocalMatch::new_with_maps(GameMap::new(), GameMap::new(), 1).unwrap();
        game.set_tool(osp_client::ToolType::Block).unwrap();
        let player = game
            .server()
            .world()
            .get_player(game.local_player_id() as usize)
            .unwrap();
        assert_eq!(player.tool(), osp_client::ToolType::Block);
        game.reload().unwrap();
    }

    #[test]
    fn default_match_uses_the_small_map() {
        let game = LocalMatch::new_with_bots(0).unwrap();
        let map = game.client_world().map().unwrap();
        assert!(map.is_solid(256, 256, 0), "the arena floor is missing");
        assert!(!map.is_solid(10, 10, 0), "the map is not compact");
        assert!(
            game.local_player().unwrap().position().z > 0.0,
            "the player did not spawn above the island"
        );
    }

    #[test]
    fn local_player_accessors_report_server_state() {
        let game = LocalMatch::new_with_maps(GameMap::new(), GameMap::new(), 1).unwrap();
        assert!(game.local_eye().is_some());
        assert!(game.local_front().is_some());
        assert_eq!(game.local_health(), Some(100));
        assert!(game.local_ammo().is_some());
        assert!(game.local_blocks().is_some());
        assert!(game.local_grenades().is_some());
        assert!(game.local_tool().is_some());
    }

    #[test]
    fn local_match_has_bots_on_the_client() {
        let game = LocalMatch::new_with_maps(GameMap::new(), GameMap::new(), 3).unwrap();
        assert_eq!(game.server().num_bots(), 3);
        for id in 1..=3 {
            assert!(game.client_world().get_player(id).is_some());
        }
        assert!(game.client_world().get_player(0).is_some());
    }

    #[test]
    fn chosen_team_weapon_and_name_reach_the_player_and_client() {
        let game = LocalMatch::new_with_maps_and_options(
            GameMap::new(),
            GameMap::new(),
            1,
            1,
            osp_client::WeaponType::Smg,
            "Tester",
        )
        .unwrap();

        let player = game
            .server()
            .world()
            .get_player(game.local_player_id() as usize)
            .unwrap();
        assert_eq!(player.team_id(), 1);
        assert_eq!(player.weapon_type(), osp_client::WeaponType::Smg);
        let persistent = game
            .server()
            .world()
            .player_persistent(game.local_player_id() as usize)
            .unwrap();
        assert_eq!(persistent.name, "Tester");

        let client = game.client_world();
        let client_player = client
            .get_player(game.local_player_id() as usize)
            .expect("the chosen player reaches the client world");
        assert_eq!(client_player.team_id(), 1);
        assert_eq!(client_player.weapon_type(), osp_client::WeaponType::Smg);
        assert_eq!(
            client
                .player_persistent(game.local_player_id() as usize)
                .unwrap()
                .name,
            "Tester"
        );
    }

    #[test]
    fn legacy_constructors_still_spawn_the_default_player() {
        let game = LocalMatch::new_with_maps(GameMap::new(), GameMap::new(), 1).unwrap();
        let player = game.local_player().unwrap();
        assert_eq!(player.team_id(), 0);
        assert_eq!(player.weapon_type(), osp_client::WeaponType::Rifle);
        assert_eq!(
            game.server()
                .world()
                .player_persistent(game.local_player_id() as usize)
                .unwrap()
                .name,
            "Player"
        );
    }
}

fn sync_local_player(server: &LocalServer, client: &mut WorldSync, local_player_id: i32) {
    let Some(source) = server.world().get_player(local_player_id as usize) else {
        return;
    };
    let position = source.position();
    let front = source.front();
    client.world.with_local_player_mut(|player, _world| {
        player.set_position(position);
        player.set_orientation(front);
    });
}
