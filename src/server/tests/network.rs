//! End-to-end network tests: our Rust client against [`NetworkServer`] over
//! real 127.0.0.1 UDP.
//!
//! The tests drive both sides from one thread (the server exposes
//! [`NetworkServer::step`]) with generous deadlines so they also pass on a slow
//! VM.

use std::time::{Duration, Instant};

use osp_client::physics::BlockActionType;
use osp_client::{GameMap, GameModeType, PlayerInput, ToolType, WeaponInput, WeaponType};
use osp_core::math::{IntVector3, Vector3};
use osp_core::server_address::{ProtocolVersion, ServerAddress};
use osp_net::{NetClient, NetClientStatus, NetEvent};
use osp_server::NetworkServer;

const TIMEOUT: Duration = Duration::from_secs(10);

fn server() -> NetworkServer {
    NetworkServer::bind_with_map(("127.0.0.1", 0), GameMap::new(), GameModeType::Ctf, 2).unwrap()
}

fn client_for(server: &NetworkServer) -> NetClient {
    let port = server.local_addr().unwrap().port();
    let address = ServerAddress::new(format!("127.0.0.1:{port}"), ProtocolVersion::V075);
    let mut client = NetClient::new();
    client.connect(&address).unwrap();
    client
}

/// Pumps both sides until `done` returns true or the deadline expires.
fn pump_until(
    server: &mut NetworkServer,
    clients: &mut [NetClient],
    timeout: Duration,
    mut done: impl FnMut(&NetworkServer, &mut [NetClient]) -> bool,
) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        for client in clients.iter_mut() {
            let _ = client.do_events(0);
        }
        if let Err(error) = server.step() {
            panic!("server step failed: {error}");
        }
        for client in clients.iter_mut() {
            let _ = client.do_events(0);
        }
        if done(server, clients) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    false
}

fn pump_for(server: &mut NetworkServer, clients: &mut [NetClient], duration: Duration) {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        for client in clients.iter_mut() {
            let _ = client.do_events(0);
        }
        server.step().unwrap();
        for client in clients.iter_mut() {
            let _ = client.do_events(0);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn join(client: &mut NetClient, team: u8, name: &str) {
    client
        .send_join(team, WeaponType::Rifle, name, 0)
        .expect("send_join");
}

#[test]
fn client_downloads_map_gets_state_and_joins() {
    let mut server = server();
    let mut clients = vec![client_for(&server)];

    assert!(
        pump_until(&mut server, &mut clients, TIMEOUT, |_, clients| {
            clients[0].status() == NetClientStatus::ReceivingMap
        }),
        "client never started receiving the map (status={:?}, string={})",
        clients[0].status(),
        clients[0].status_string()
    );
    assert!(
        clients[0].map_size() > 0,
        "MapStart carried an empty map size"
    );

    assert!(
        pump_until(&mut server, &mut clients, TIMEOUT, |_, clients| {
            clients[0].status() == NetClientStatus::Connected
        }),
        "client never finished the map (status={:?}, string={}, received={})",
        clients[0].status(),
        clients[0].status_string(),
        clients[0].map_received_bytes()
    );
    assert!(clients[0].is_connected());
    assert!(
        !clients[0].extensions().is_empty(),
        "no extensions negotiated"
    );

    let local_id = clients[0]
        .local_player_id()
        .expect("StateData did not assign a local player");
    // The two bots were spawned before the client connected, so they arrive in
    // the initial packet stream.
    assert!(
        clients[0].world().unwrap().num_players() >= 2,
        "the client did not create the initial player list"
    );

    join(&mut clients[0], 1, "rusttest");
    assert!(
        pump_until(&mut server, &mut clients, TIMEOUT, |_, clients| {
            clients[0]
                .world()
                .and_then(|world| world.get_local_player())
                .is_some()
        }),
        "client never saw its own player after joining"
    );
    assert!(
        pump_until(&mut server, &mut clients, TIMEOUT, |server, _| {
            server
                .local_server()
                .world()
                .get_player(local_id as usize)
                .is_some()
        }),
        "the server did not spawn the joining player"
    );

    let status = server.status();
    assert_eq!(status.peers, 1);
    assert_eq!(status.joined, 1);
    assert_eq!(status.mode, GameModeType::Ctf);
    assert_eq!(status.bots, 2);

    let name = server
        .local_server()
        .world()
        .player_persistent(local_id as usize)
        .unwrap()
        .name
        .clone();
    assert_eq!(name, "rusttest");
    assert_eq!(
        server
            .local_server()
            .world()
            .get_player(local_id as usize)
            .unwrap()
            .team_id(),
        1
    );

    // WorldUpdate packets move the bots on the client.
    let before = clients[0]
        .world()
        .unwrap()
        .get_player(0)
        .unwrap()
        .position();
    pump_for(&mut server, &mut clients, Duration::from_millis(400));
    let after = clients[0]
        .world()
        .unwrap()
        .get_player(0)
        .unwrap()
        .position();
    assert_ne!(before, after, "the client never applied a WorldUpdate");
}

#[test]
fn client_position_and_chat_reach_the_server_and_echo() {
    let mut server = server();
    let mut clients = vec![client_for(&server)];

    assert!(pump_until(
        &mut server,
        &mut clients,
        TIMEOUT,
        |_, clients| clients[0].status() == NetClientStatus::Connected
    ));
    let local_id = clients[0].local_player_id().unwrap();
    join(&mut clients[0], 0, "walker");
    assert!(pump_until(
        &mut server,
        &mut clients,
        TIMEOUT,
        |_, clients| clients[0]
            .world()
            .and_then(|world| world.get_local_player())
            .is_some()
    ));

    // Move the client-side player and send its authoritative position.
    let mut target = clients[0]
        .world()
        .unwrap()
        .get_local_player()
        .unwrap()
        .position();
    target.x = 240.0;
    target.y = 240.0;
    clients[0]
        .world_mut()
        .unwrap()
        .with_local_player_mut(|player, _| player.set_position(target));
    clients[0].send_position().unwrap();

    assert!(
        pump_until(&mut server, &mut clients, TIMEOUT, |server, _| {
            server
                .local_server()
                .world()
                .get_player(local_id as usize)
                .map(|player| {
                    (player.position().x - 240.0).abs() < 0.01
                        && (player.position().y - 240.0).abs() < 0.01
                })
                .unwrap_or(false)
        }),
        "the server did not apply the client position"
    );

    let mut chat_seen = false;
    client_send_chat(&mut clients[0], "hello from the rust test");
    assert!(
        pump_until(&mut server, &mut clients, TIMEOUT, |_, clients| {
            for event in clients[0].take_events() {
                if let NetEvent::Chat { text, .. } = event {
                    if text.contains("hello from the rust test") {
                        chat_seen = true;
                    }
                }
            }
            chat_seen
        }),
        "the chat message was not echoed back"
    );
}

fn client_send_chat(client: &mut NetClient, text: &str) {
    client.send_chat(text, true).unwrap();
}

/// The exact client calls the app's remote session makes every frame: input,
/// weapon input, tool, position and orientation must all reach the server.
#[test]
fn app_session_call_sequence_reaches_the_server() {
    let mut server = server();
    let mut clients = vec![client_for(&server)];

    assert!(pump_until(
        &mut server,
        &mut clients,
        TIMEOUT,
        |_, clients| clients[0].status() == NetClientStatus::Connected
    ));
    let local_id = clients[0].local_player_id().unwrap();
    join(&mut clients[0], 0, "appsession");
    assert!(pump_until(
        &mut server,
        &mut clients,
        TIMEOUT,
        |_, clients| clients[0]
            .world()
            .and_then(|world| world.get_local_player())
            .is_some()
    ));

    // Tool selection is predicted locally, then sent with `send_tool`.
    clients[0]
        .world_mut()
        .unwrap()
        .with_local_player_mut(|player, world| player.set_tool(world, ToolType::Block))
        .unwrap()
        .unwrap();
    clients[0].send_tool().unwrap();
    assert!(
        pump_until(&mut server, &mut clients, TIMEOUT, |server, _| {
            server
                .local_server()
                .world()
                .get_player(local_id as usize)
                .map(|player| player.tool() == ToolType::Block)
                .unwrap_or(false)
        }),
        "the server did not receive the tool change"
    );

    // Position and orientation travel together on the app's 20 Hz timer.
    let mut target = clients[0]
        .world()
        .unwrap()
        .get_local_player()
        .unwrap()
        .position();
    target.x = 240.0;
    target.y = 240.0;
    clients[0]
        .world_mut()
        .unwrap()
        .with_local_player_mut(|player, _| player.set_position(target));
    clients[0].send_position().unwrap();
    clients[0]
        .send_orientation(Vector3::make(1.0, 0.0, 0.0))
        .unwrap();
    assert!(
        pump_until(&mut server, &mut clients, TIMEOUT, |server, _| {
            server
                .local_server()
                .world()
                .get_player(local_id as usize)
                .map(|player| {
                    (player.position().x - 240.0).abs() < 0.01
                        && (player.position().y - 240.0).abs() < 0.01
                        && player.front().x > 0.9
                })
                .unwrap_or(false)
        }),
        "the server did not receive the app's position/orientation sequence"
    );

    // Movement bits and the fire button are deduplicated by NetClient but
    // still delivered on change.
    let input = PlayerInput {
        move_forward: true,
        ..PlayerInput::default()
    };
    let weapon_input = WeaponInput {
        primary: true,
        secondary: false,
    };
    clients[0].send_player_input(input).unwrap();
    clients[0].send_weapon_input(weapon_input).unwrap();
    assert!(
        pump_until(&mut server, &mut clients, TIMEOUT, |server, _| {
            server
                .local_server()
                .world()
                .get_player(local_id as usize)
                .map(|player| player.input().move_forward && player.weapon_input().primary)
                .unwrap_or(false)
        }),
        "the server did not receive the app's input/weapon sequence"
    );
}

#[test]
fn block_actions_change_the_server_map() {
    let mut server = server();
    let mut clients = vec![client_for(&server)];

    assert!(pump_until(
        &mut server,
        &mut clients,
        TIMEOUT,
        |_, clients| clients[0].status() == NetClientStatus::Connected
    ));
    join(&mut clients[0], 0, "builder");
    assert!(pump_until(
        &mut server,
        &mut clients,
        TIMEOUT,
        |_, clients| clients[0]
            .world()
            .and_then(|world| world.get_local_player())
            .is_some()
    ));

    let position = IntVector3::make(64, 64, 20);
    clients[0]
        .send_block_action(position, BlockActionType::Create)
        .unwrap();
    assert!(
        pump_until(&mut server, &mut clients, TIMEOUT, |server, _| {
            server
                .local_server()
                .world()
                .map()
                .map(|map| map.is_solid(position.x, position.y, position.z))
                .unwrap_or(false)
        }),
        "the block was not created on the authoritative map"
    );
    // The action was also broadcast to the joining client. The client keeps
    // block changes in an overlay until the world applies them.
    pump_for(&mut server, &mut clients, Duration::from_millis(300));
    clients[0].world_mut().unwrap().advance(0.0).unwrap();
    assert!(
        clients[0]
            .world()
            .and_then(|world| world.map())
            .map(|map| map.is_solid(position.x, position.y, position.z))
            .unwrap_or(false),
        "the client never applied the echoed BlockAction"
    );

    clients[0]
        .send_block_action(position, BlockActionType::Dig)
        .unwrap();
    assert!(
        pump_until(&mut server, &mut clients, TIMEOUT, |server, _| {
            server
                .local_server()
                .world()
                .map()
                .map(|map| !map.is_solid(position.x, position.y, position.z))
                .unwrap_or(false)
        }),
        "the block was not destroyed on the authoritative map"
    );
}

#[test]
fn two_clients_see_each_other() {
    let mut server =
        NetworkServer::bind_with_map(("127.0.0.1", 0), GameMap::new(), GameModeType::Ctf, 0)
            .unwrap();
    let mut clients = vec![client_for(&server), client_for(&server)];

    assert!(pump_until(
        &mut server,
        &mut clients,
        TIMEOUT,
        |_, clients| clients[0].status() == NetClientStatus::Connected
    ));
    let first_id = clients[0].local_player_id().unwrap();
    join(&mut clients[0], 0, "first");
    assert!(pump_until(
        &mut server,
        &mut clients,
        TIMEOUT,
        |_, clients| clients[0]
            .world()
            .and_then(|world| world.get_local_player())
            .is_some()
    ));

    assert!(pump_until(
        &mut server,
        &mut clients,
        TIMEOUT,
        |_, clients| clients[1].status() == NetClientStatus::Connected
    ));
    let second_id = clients[1].local_player_id().unwrap();
    assert_ne!(first_id, second_id);
    join(&mut clients[1], 1, "second");
    assert!(pump_until(
        &mut server,
        &mut clients,
        TIMEOUT,
        |_, clients| clients[1]
            .world()
            .and_then(|world| world.get_local_player())
            .is_some()
    ));

    assert!(pump_until(
        &mut server,
        &mut clients,
        TIMEOUT,
        |_, clients| {
            clients[0]
                .world()
                .and_then(|world| world.get_player(second_id as usize))
                .is_some()
                && clients[1]
                    .world()
                    .and_then(|world| world.get_player(first_id as usize))
                    .is_some()
        }
    ));

    let status = server.status();
    assert_eq!(status.peers, 2);
    assert_eq!(status.joined, 2);

    // Both players are also visible in the authoritative world with their
    // chosen teams.
    let world = server.local_server().world();
    assert_eq!(world.get_player(first_id as usize).unwrap().team_id(), 0);
    assert_eq!(world.get_player(second_id as usize).unwrap().team_id(), 1);

    // Movement and weapon input are relayed to the other client (piqueserver
    // `broadcast_contained(..., sender=self)`), which is what plays remote
    // shots and animations.
    let movement = PlayerInput {
        move_forward: true,
        crouch: true,
        ..PlayerInput::default()
    };
    let weapon = WeaponInput {
        primary: true,
        secondary: false,
    };
    clients[0].send_player_input(movement).unwrap();
    clients[0].send_weapon_input(weapon).unwrap();
    assert!(
        pump_until(&mut server, &mut clients, TIMEOUT, |_, clients| {
            clients[1]
                .world()
                .and_then(|world| world.get_player(first_id as usize))
                .map(|player| player.input().move_forward && player.weapon_input().primary)
                .unwrap_or(false)
        }),
        "the second client never received the first client's input/weapon input"
    );

    // The sender must not receive its own input echo.
    let sender = clients[0].world().unwrap().get_local_player().unwrap();
    assert!(!sender.input().move_forward);
    assert!(!sender.weapon_input().primary);
}

#[test]
fn forward_input_moves_horizontally_without_lifting() {
    // A flat, solid floor isolates movement from terrain climbing/gravity.
    let mut map = GameMap::new();
    for x in 0..512 {
        for y in 0..512 {
            map.set(x, y, 32, true, 0x0064_00ff, true);
        }
    }
    let mut server =
        NetworkServer::bind_with_map(("127.0.0.1", 0), map, GameModeType::Ctf, 0).unwrap();
    let mut clients = vec![client_for(&server)];

    assert!(pump_until(
        &mut server,
        &mut clients,
        TIMEOUT,
        |_, clients| clients[0].status() == NetClientStatus::Connected
    ));
    let local_id = clients[0].local_player_id().unwrap();
    join(&mut clients[0], 0, "forward");
    assert!(pump_until(
        &mut server,
        &mut clients,
        TIMEOUT,
        |server, clients| clients[0]
            .world()
            .and_then(|world| world.get_local_player())
            .is_some()
            && server
                .local_server()
                .world()
                .get_player(local_id as usize)
                .is_some()
    ));

    // Let the spawn fall settle on the floor before measuring.
    pump_for(&mut server, &mut clients, Duration::from_millis(1200));

    let start = server
        .local_server()
        .world()
        .get_player(local_id as usize)
        .unwrap()
        .position();

    let deadline = Instant::now() + Duration::from_millis(700);
    while Instant::now() < deadline {
        clients[0]
            .send_player_input(PlayerInput {
                move_forward: true,
                ..PlayerInput::default()
            })
            .unwrap();
        clients[0]
            .send_orientation(Vector3::make(1.0, 0.0, 0.0))
            .unwrap();
        server.step().unwrap();
        let _ = clients[0].do_events(0);
        std::thread::sleep(Duration::from_millis(2));
    }

    let end = server
        .local_server()
        .world()
        .get_player(local_id as usize)
        .unwrap()
        .position();
    assert!(
        (end.z - start.z).abs() < 1.0,
        "forward input lifted the player: {start:?} -> {end:?}"
    );
    assert!(
        (end.x - start.x).abs() + (end.y - start.y).abs() > 0.1,
        "forward input did not move the player: {start:?} -> {end:?}"
    );
    eprintln!("forward: {start:?} -> {end:?}");
}

#[test]
fn idle_player_stays_on_the_floor() {
    let mut map = GameMap::new();
    for x in 0..512 {
        for y in 0..512 {
            map.set(x, y, 32, true, 0x0064_00ff, true);
        }
    }
    let mut server =
        NetworkServer::bind_with_map(("127.0.0.1", 0), map, GameModeType::Ctf, 0).unwrap();
    let mut clients = vec![client_for(&server)];
    assert!(pump_until(&mut server, &mut clients, TIMEOUT, |_, c| {
        c[0].status() == NetClientStatus::Connected
    }));
    let id = clients[0].local_player_id().unwrap();
    join(&mut clients[0], 0, "idle");
    assert!(pump_until(&mut server, &mut clients, TIMEOUT, |s, c| {
        c[0].world()
            .and_then(|w| w.get_local_player())
            .is_some()
            && s.local_server().world().get_player(id as usize).is_some()
    }));
    pump_for(&mut server, &mut clients, Duration::from_millis(1200));
    let start = server
        .local_server()
        .world()
        .get_player(id as usize)
        .unwrap()
        .position();
    pump_for(&mut server, &mut clients, Duration::from_millis(700));
    let end = server
        .local_server()
        .world()
        .get_player(id as usize)
        .unwrap()
        .position();
    eprintln!("idle: {start:?} -> {end:?}");
    assert!((end.z - start.z).abs() < 1.0, "idle player moved in z: {start:?} -> {end:?}");
}
