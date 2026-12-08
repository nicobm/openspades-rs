//! End-to-end loopback: local server snapshots applied to a client World.

use osp_client::{GameMap, GameProperties, World};
use osp_core::server_address::ProtocolVersion;
use osp_net::WorldSync;
use osp_server::LocalServer;

fn client_world() -> World {
    let mut world = World::new(GameProperties::new(ProtocolVersion::V075));
    world.set_map(Some(GameMap::new()));
    world
}

#[test]
fn server_snapshots_drive_the_client_world() {
    let mut server = LocalServer::new(GameMap::new());
    server.spawn_default_bots(3).unwrap();

    let mut client = WorldSync::new(client_world());
    for packet in server.initial_packets() {
        client.apply(packet).unwrap();
    }

    for id in 0..3 {
        assert!(
            client.world.get_player(id).is_some(),
            "client did not create bot {id}"
        );
    }

    let before: Vec<_> = (0..3)
        .map(|id| client.world.get_player(id).unwrap().position())
        .collect();

    server.advance(1.0).unwrap();
    for packet in server.snapshot() {
        client.apply(packet).unwrap();
    }

    let after: Vec<_> = (0..3)
        .map(|id| client.world.get_player(id).unwrap().position())
        .collect();
    assert_ne!(before, after, "client positions did not update");
}

#[test]
fn initial_packets_build_a_ctf_state() {
    let mut server = LocalServer::new(GameMap::new());
    server.spawn_default_bots(1).unwrap();

    let mut client = WorldSync::new(client_world());
    for packet in server.initial_packets() {
        client.apply(packet).unwrap();
    }

    let mode = client.world.get_mode().expect("mode was not set");
    assert_eq!(mode.mode_type(), osp_client::GameModeType::Ctf);
    assert_eq!(client.world.get_team(0).name, "Blue");
    assert_eq!(client.world.get_team(1).name, "Green");
}
