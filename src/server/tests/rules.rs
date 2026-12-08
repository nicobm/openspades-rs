//! Round-rule tests: CTF intel flow, TC progress, respawns and the client
//! `WorldSync` applying the resulting packets.

use osp_client::game_mode::{CtfGameMode, TcGameMode};
use osp_client::physics::KillType;
use osp_client::{GameMap, GameModeType, GameProperties, WeaponType, World};
use osp_core::math::Vector3;
use osp_core::server_address::ProtocolVersion;
use osp_net::WorldSync;
use osp_net::server::ServerPacket;
use osp_server::{LocalMatch, LocalServer};

const STEP: f32 = 1.0 / 60.0;

fn ctf_mode(server: &LocalServer) -> &CtfGameMode {
    server
        .world()
        .get_mode()
        .expect("a game mode")
        .as_any()
        .downcast_ref::<CtfGameMode>()
        .expect("a CTF mode")
}

fn tc_mode(server: &LocalServer) -> &TcGameMode {
    server
        .world()
        .get_mode()
        .expect("a game mode")
        .as_any()
        .downcast_ref::<TcGameMode>()
        .expect("a TC mode")
}

fn teleport(server: &mut LocalServer, player_id: i32, position: Vector3) {
    server
        .world_mut()
        .with_player_mut(player_id as usize, |player, _| {
            player.set_position(position);
            player.set_velocity(Vector3::zero());
        })
        .expect("player exists");
}

fn advance_for(server: &mut LocalServer, seconds: f32) -> Vec<ServerPacket> {
    let steps = (seconds / STEP).round() as usize;
    let mut packets = Vec::new();
    for _ in 0..steps {
        server.advance(STEP).unwrap();
        packets.extend(server.snapshot());
    }
    packets
}

fn any_packet(packets: &[ServerPacket], pred: impl Fn(&ServerPacket) -> bool) -> bool {
    packets.iter().any(pred)
}

fn client_world() -> World {
    let mut world = World::new(GameProperties::new(ProtocolVersion::V075));
    world.set_map(Some(GameMap::new()));
    world
}

#[test]
fn ctf_pickup_drop_capture_and_win() {
    let mut server = LocalServer::new(GameMap::new());
    let player_id = server.spawn_player(0, WeaponType::Rifle, "Player").unwrap();

    // Walk onto the enemy intel at its base.
    let enemy_flag = ctf_mode(&server).team(1).flag_pos;
    teleport(&mut server, player_id, enemy_flag);
    let packets = advance_for(&mut server, STEP);
    assert!(
        any_packet(&packets, |packet| matches!(
            packet,
            ServerPacket::IntelPickup { player_id: id } if *id == player_id as u8
        )),
        "no IntelPickup packet: {packets:?}"
    );
    let team = ctf_mode(&server).team(0);
    assert!(team.has_intel);
    assert_eq!(team.carrier, player_id as u32);
    assert!(
        any_packet(&packets, |packet| matches!(
            packet,
            ServerPacket::StateData(_)
        )),
        "intel pickup did not refresh StateData"
    );

    // Dying drops the intel at the death position.
    server
        .world_mut()
        .with_player_mut(player_id as usize, |player, world| {
            player.killed_by(world, KillType::Weapon, 0, 5)
        })
        .unwrap()
        .unwrap();
    let packets = advance_for(&mut server, STEP);
    let drop_pos = packets
        .iter()
        .find_map(|packet| match packet {
            ServerPacket::IntelDrop { position, .. } => Some(*position),
            _ => None,
        })
        .expect("no IntelDrop packet");
    let team = ctf_mode(&server).team(0);
    assert!(!team.has_intel);
    assert_eq!(team.carrier, 0);
    assert_eq!(ctf_mode(&server).team(1).flag_pos, drop_pos);

    // Respawn, pick the flag up again and score the winning capture.
    let packets = advance_for(&mut server, 5.5);
    assert!(any_packet(&packets, |packet| matches!(
        packet,
        ServerPacket::CreatePlayer { player_id: id, .. } if *id == player_id as u8
    )));
    let enemy_flag = ctf_mode(&server).team(1).flag_pos;
    teleport(&mut server, player_id, enemy_flag);
    advance_for(&mut server, STEP);
    assert!(ctf_mode(&server).team(0).has_intel);

    server
        .world_mut()
        .get_mode_mut()
        .unwrap()
        .as_any_mut()
        .downcast_mut::<CtfGameMode>()
        .unwrap()
        .team_mut(0)
        .score = 9;

    let own_base = ctf_mode(&server).team(0).base_pos;
    teleport(&mut server, player_id, own_base);
    let packets = advance_for(&mut server, STEP);
    assert!(
        any_packet(&packets, |packet| matches!(
            packet,
            ServerPacket::IntelCapture {
                player_id: id,
                winning: true
            } if *id == player_id as u8
        )),
        "no winning IntelCapture packet: {packets:?}"
    );
    assert!(
        any_packet(&packets, |packet| matches!(
            packet,
            ServerPacket::StateData(_)
        )),
        "winning capture did not refresh StateData"
    );

    // Vanilla win: scores and intel state reset to zero, flags go home.
    let ctf = ctf_mode(&server);
    assert_eq!(ctf.team(0).score, 0);
    assert_eq!(ctf.team(1).score, 0);
    assert!(!ctf.team(0).has_intel);
    assert_eq!(ctf.team(1).flag_pos, ctf.team(1).base_pos);
    assert_eq!(server.rules().last_winner(), Some(0));
    assert_eq!(server.rules().round(), 1);
}

#[test]
fn ctf_disconnect_drops_intel() {
    let mut server = LocalServer::new(GameMap::new());
    let player_id = server.spawn_player(0, WeaponType::Rifle, "Player").unwrap();
    let enemy_flag = ctf_mode(&server).team(1).flag_pos;
    teleport(&mut server, player_id, enemy_flag);
    advance_for(&mut server, STEP);
    assert!(ctf_mode(&server).team(0).has_intel);

    server.disconnect_player(player_id).unwrap();
    let packets = server.snapshot();
    assert!(
        any_packet(&packets, |packet| matches!(
            packet,
            ServerPacket::IntelDrop { player_id: id, .. } if *id == player_id as u8
        )),
        "disconnect did not drop the intel: {packets:?}"
    );
    assert!(any_packet(&packets, |packet| matches!(
        packet,
        ServerPacket::PlayerLeft { player_id: id } if *id == player_id as u8
    )));
    assert!(server.world().get_player(player_id as usize).is_none());
    assert!(!ctf_mode(&server).team(0).has_intel);
}

#[test]
fn death_schedules_and_respawn_fires() {
    let mut server = LocalServer::new(GameMap::new());
    let player_id = server.spawn_player(0, WeaponType::Rifle, "Player").unwrap();
    let spawn = server.rules().spawn_position(0);

    server
        .world_mut()
        .with_player_mut(player_id as usize, |player, world| {
            player.killed_by(world, KillType::Weapon, 0, 5)
        })
        .unwrap()
        .unwrap();

    let packets = advance_for(&mut server, STEP);
    let respawn_time = packets
        .iter()
        .find_map(|packet| match packet {
            ServerPacket::KillAction {
                victim,
                respawn_time,
                ..
            } if *victim == player_id as u8 => Some(*respawn_time),
            _ => None,
        })
        .expect("no KillAction packet");
    assert_eq!(respawn_time, 5);
    assert!(
        !server
            .world()
            .get_player(player_id as usize)
            .unwrap()
            .is_alive()
    );

    let packets = advance_for(&mut server, 4.0);
    assert!(
        !any_packet(&packets, |packet| matches!(
            packet,
            ServerPacket::CreatePlayer { .. }
        )),
        "respawned too early"
    );
    assert!(
        !server
            .world()
            .get_player(player_id as usize)
            .unwrap()
            .is_alive()
    );

    let packets = advance_for(&mut server, 1.2);
    assert!(any_packet(&packets, |packet| matches!(
        packet,
        ServerPacket::CreatePlayer { player_id: id, .. } if *id == player_id as u8
    )));
    let player = server.world().get_player(player_id as usize).unwrap();
    assert!(player.is_alive());
    assert_eq!(player.health(), 100);
    let position = player.position();
    let horizontal = ((position.x - spawn.x).powi(2) + (position.y - spawn.y).powi(2)).sqrt();
    assert!(horizontal < 0.01, "respawned away from the spawn point");
    assert!((position.z - spawn.z).abs() < 1.5);
}

#[test]
fn tc_progress_ownership_and_win_reset() {
    let mut server = LocalServer::new_tc(GameMap::new());
    let player_id = server.spawn_player(0, WeaponType::Rifle, "Player").unwrap();
    assert_eq!(server.rules().mode(), GameModeType::Tc);
    assert_eq!(tc_mode(&server).num_territories(), 5);

    let first = tc_mode(&server).territory(0).unwrap().pos;
    teleport(&mut server, player_id, first);
    let packets = advance_for(&mut server, 1.0);
    assert!(
        any_packet(&packets, |packet| matches!(
            packet,
            ServerPacket::ProgressBar {
                territory_id: 0,
                capturing_team: 0,
                rate: 1,
                progress,
            } if *progress > 0.0
        )),
        "no territory progress: {packets:?}"
    );
    assert_eq!(tc_mode(&server).territory(0).unwrap().owner_team_id, 2);

    let packets = advance_for(&mut server, 20.0);
    assert!(
        any_packet(&packets, |packet| matches!(
            packet,
            ServerPacket::TerritoryCapture {
                territory_id: 0,
                winning: false,
                state: 0,
            }
        )),
        "territory was not captured: {packets:?}"
    );
    assert_eq!(tc_mode(&server).territory(0).unwrap().owner_team_id, 0);
    assert_eq!(server.rules().tc_captures()[0], 1);
    assert!(
        any_packet(&packets, |packet| matches!(
            packet,
            ServerPacket::StateData(_)
        )),
        "ownership change did not refresh StateData"
    );

    // Own four territories; capturing the last neutral one wins the round.
    {
        let tc = server
            .world_mut()
            .get_mode_mut()
            .unwrap()
            .as_any_mut()
            .downcast_mut::<TcGameMode>()
            .unwrap();
        for index in 2..5 {
            tc.territory_mut(index).unwrap().owner_team_id = 0;
        }
    }
    let last = tc_mode(&server).territory(1).unwrap().pos;
    teleport(&mut server, player_id, last);
    let packets = advance_for(&mut server, 20.5);
    assert!(
        any_packet(&packets, |packet| matches!(
            packet,
            ServerPacket::TerritoryCapture {
                territory_id: 1,
                winning: true,
                state: 0,
            }
        )),
        "winning territory capture missing: {packets:?}"
    );
    assert_eq!(server.rules().last_winner(), Some(0));
    assert_eq!(server.rules().round(), 1);
    for index in 0..5 {
        assert_eq!(
            tc_mode(&server).territory(index).unwrap().owner_team_id,
            2,
            "territory {index} was not reset"
        );
    }
}

#[test]
fn tc_packets_apply_to_world_sync() {
    let mut server = LocalServer::new_tc(GameMap::new());
    let player_id = server.spawn_player(0, WeaponType::Rifle, "Player").unwrap();

    let mut client = WorldSync::new(client_world());
    for packet in server.initial_packets() {
        client.apply(packet).unwrap();
    }
    let mode = client.world.get_mode().expect("client mode");
    assert_eq!(mode.mode_type(), GameModeType::Tc);
    let tc = mode.as_any().downcast_ref::<TcGameMode>().unwrap();
    assert_eq!(tc.num_territories(), 5);
    assert_eq!(tc.territory(0).unwrap().owner_team_id, 2);

    let first = tc_mode(&server).territory(0).unwrap().pos;
    teleport(&mut server, player_id, first);

    let mut saw_progress = false;
    let mut saw_capture = false;
    for _ in 0..1210 {
        server.advance(STEP).unwrap();
        for packet in server.snapshot() {
            saw_progress |= matches!(
                packet,
                ServerPacket::ProgressBar {
                    territory_id: 0,
                    ..
                }
            );
            saw_capture |= matches!(
                packet,
                ServerPacket::TerritoryCapture {
                    territory_id: 0,
                    ..
                }
            );
            client.apply(packet).unwrap();
        }
    }
    assert!(saw_progress, "client never saw a progress update");
    assert!(saw_capture, "client never saw a capture");
    let tc = client
        .world
        .get_mode()
        .unwrap()
        .as_any()
        .downcast_ref::<TcGameMode>()
        .unwrap();
    assert_eq!(tc.territory(0).unwrap().owner_team_id, 0);
}

#[test]
fn local_match_syncs_ctf_capture_to_client() {
    let mut game = LocalMatch::new_with_maps(GameMap::new(), GameMap::new(), 0).unwrap();
    let player_id = game.local_player_id();

    let enemy_flag = ctf_mode(game.server()).team(1).flag_pos;
    teleport(game.server_mut(), player_id, enemy_flag);
    game.advance(STEP).unwrap();

    let ctf = game
        .client_world()
        .get_mode()
        .unwrap()
        .as_any()
        .downcast_ref::<CtfGameMode>()
        .unwrap();
    assert!(ctf.team(0).has_intel, "client missed the intel pickup");
    assert_eq!(ctf.team(0).carrier, player_id as u32);

    let own_base = ctf_mode(game.server()).team(0).base_pos;
    teleport(game.server_mut(), player_id, own_base);
    game.advance(STEP).unwrap();

    let ctf = game
        .client_world()
        .get_mode()
        .unwrap()
        .as_any()
        .downcast_ref::<CtfGameMode>()
        .unwrap();
    assert_eq!(ctf.team(0).score, 1, "client missed the capture");
    assert!(!ctf.team(0).has_intel);
}

#[test]
fn bots_walk_toward_their_objective() {
    let mut server = LocalServer::new(GameMap::new());
    server.spawn_default_bots(2).unwrap();

    let goal = ctf_mode(&server).team(1).base_pos;
    let before = {
        let position = server.world().get_player(0).unwrap().position();
        horizontal(position, goal)
    };
    advance_for(&mut server, 2.0);
    let after = {
        let position = server.world().get_player(0).unwrap().position();
        horizontal(position, goal)
    };
    assert!(
        after < before - 0.5,
        "bot did not approach its objective: {before} -> {after}"
    );
}

fn horizontal(a: Vector3, b: Vector3) -> f32 {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    (dx * dx + dy * dy).sqrt()
}
