//! Live probe against a real piqueserver (Ace of Spades 0.75 protocol).
//!
//! Usage:
//!     cargo run --example probe -- [aos://127.0.0.1:32887:0.75]
//!
//! The example is intentionally dependency-free: it uses only the standard
//! library plus the crate's own dependencies. It connects, pumps the ENet
//! transport for up to 20 seconds, reports every visible step of the
//! handshake/map transfer, joins once the map is loaded and then keeps the
//! session alive with a few in-game packets.
//!
//! Exit codes: 0 = connected and joined, 1 = fatal error, 2 = timeout.

use std::process::ExitCode;
use std::time::{Duration, Instant};

use osp_client::PlayerInput;
use osp_client::physics::WeaponType;
use osp_core::math::Vector3;
use osp_core::server_address::{ProtocolVersion, ServerAddress};
use osp_net::{NetClient, NetClientStatus, NetEvent};

const DEFAULT_ADDRESS: &str = "aos://127.0.0.1:32887:0.75";
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);
const JOIN_NAME: &str = "rustprobe";

fn main() -> ExitCode {
    let argument = std::env::args().nth(1);
    let text = argument.as_deref().unwrap_or(DEFAULT_ADDRESS);
    let address = ServerAddress::new(text, ProtocolVersion::V075);

    println!("probe: connecting to {text}");
    let mut client = NetClient::new();
    if let Err(error) = client.connect(&address) {
        eprintln!("probe: connect failed: {error}");
        return ExitCode::from(1);
    }

    let started = Instant::now();
    let mut last_status = client.status();
    let mut last_status_string = client.status_string().to_owned();
    let mut last_map_received = 0u64;
    let mut last_progress_print = Instant::now();
    let mut last_connecting_print = Instant::now();
    let mut join_sent = false;
    let mut state_data_seen = false;
    let mut joined = false;
    let mut joined_at: Option<Instant> = None;
    let mut chat_sent = false;
    let mut chat_echoed = false;
    let mut last_game_packet = Instant::now();
    let mut step = 0u32;
    // Highly repetitive: large enough that ENet's range coder compresses the
    // outgoing datagram, which exercises the encoder against the server.
    let chat_body = "0123456789".repeat(20);

    loop {
        if started.elapsed() > PROBE_TIMEOUT {
            println!(
                "probe: TIMEOUT after {:?} (status={}, state_data={}, join_sent={}, joined={})",
                started.elapsed(),
                client.status().as_str(),
                state_data_seen,
                join_sent,
                joined
            );
            if client.status() != NetClientStatus::NotConnected {
                client.disconnect();
            }
            return ExitCode::from(2);
        }

        if let Err(error) = client.do_events(20) {
            eprintln!("probe: do_events failed: {error}");
            return ExitCode::from(1);
        }

        for event in client.take_events() {
            match &event {
                NetEvent::Chat {
                    player_id,
                    chat_type,
                    text,
                } => {
                    println!("probe: chat player={player_id} type={chat_type}: {text}");
                    if text.contains("0123456789") {
                        chat_echoed = true;
                    }
                }
                NetEvent::Kill {
                    victim,
                    killer,
                    kill_type,
                    respawn_time,
                } => println!(
                    "probe: kill victim={victim} killer={killer} type={kill_type} respawn={respawn_time}"
                ),
                NetEvent::PlayerLeft { player_id } => {
                    println!("probe: player left id={player_id}")
                }
                NetEvent::IntelPickup { player_id } => {
                    println!("probe: intel pickup player={player_id}")
                }
                NetEvent::IntelDrop { player_id } => {
                    println!("probe: intel drop player={player_id}")
                }
                NetEvent::IntelCapture { player_id, winning } => {
                    println!("probe: intel capture player={player_id} winning={winning}")
                }
                NetEvent::TerritoryCapture {
                    territory_id,
                    state,
                    winning,
                } => println!(
                    "probe: territory capture id={territory_id} state={state} winning={winning}"
                ),
                NetEvent::MapLoaded => println!("probe: map decoded (MapLoaded)"),
                NetEvent::Disconnected { reason } => {
                    println!("probe: disconnected: {reason}")
                }
            }
        }

        let status = client.status();
        if status != last_status {
            println!(
                "probe: status {:?} -> {:?} ({})",
                last_status,
                status,
                client.status_string()
            );
            last_status = status;
        }
        let status_string = client.status_string().to_owned();
        if status_string != last_status_string {
            println!("probe: status string: {status_string}");
            last_status_string = status_string;
        }

        match status {
            NetClientStatus::Connecting => {
                if last_connecting_print.elapsed() >= Duration::from_millis(500) {
                    println!(
                        "probe: connecting (extensions={}, status={})",
                        client.extensions().len(),
                        client.status_string()
                    );
                    last_connecting_print = Instant::now();
                }
            }
            NetClientStatus::ReceivingMap => {
                let size = client.map_size();
                let received = client.map_received_bytes();
                let progress = client.map_receiving_progress().unwrap_or(0.0);
                if received != last_map_received
                    && last_progress_print.elapsed() >= Duration::from_millis(500)
                {
                    println!(
                        "probe: map size={size} received={received} progress={:.1}%",
                        progress * 100.0
                    );
                    last_map_received = received;
                    last_progress_print = Instant::now();
                }
            }
            NetClientStatus::Connected => {
                if !state_data_seen && client.local_player_id().is_some() {
                    state_data_seen = true;
                    println!(
                        "probe: StateData received, local_player_id={:?}, players={}",
                        client.local_player_id(),
                        client.world().map(|world| world.num_players()).unwrap_or(0)
                    );
                }

                if state_data_seen && !join_sent {
                    match client.send_join(1, WeaponType::Rifle, JOIN_NAME, 0) {
                        Ok(()) => {
                            join_sent = true;
                            println!("probe: sent join (team=1 weapon=rifle name={JOIN_NAME})");
                        }
                        Err(error) => {
                            println!("probe: join not possible yet: {error}");
                        }
                    }
                }

                let spawned = client
                    .world()
                    .and_then(|world| world.get_local_player())
                    .is_some();
                if join_sent && spawned {
                    if !joined {
                        joined = true;
                        joined_at = Some(Instant::now());
                        println!(
                            "probe: joined, local player spawned at {:?}",
                            client
                                .world()
                                .and_then(|world| world.get_local_player())
                                .map(|player| player.position())
                        );
                    }

                    if !chat_sent {
                        match client.send_chat(&chat_body, true) {
                            Ok(()) => {
                                chat_sent = true;
                                println!("probe: sent global chat (compressed datagram test)");
                            }
                            Err(error) => println!("probe: send_chat failed: {error}"),
                        }
                    }

                    if last_game_packet.elapsed() >= Duration::from_millis(400) {
                        step = step.wrapping_add(1);
                        let orientation = Vector3::make(1.0, 0.0, 0.0);
                        let _ = client.send_orientation(orientation);
                        if let Err(error) = client.send_position() {
                            println!("probe: send_position failed: {error}");
                        }
                        let mut input = PlayerInput::default();
                        input.move_forward = step % 2 == 1;
                        let _ = client.send_player_input(input);
                        last_game_packet = Instant::now();
                    }
                }
            }
            NetClientStatus::NotConnected => {}
        }

        if let Some(since) = joined_at {
            let settle = if chat_echoed {
                Duration::from_millis(1_200)
            } else {
                Duration::from_millis(3_500)
            };
            if since.elapsed() >= settle {
                let players = client.world().map(|world| world.num_players()).unwrap_or(0);
                println!(
                    "probe: OK connected={} state_data={} joined={} chat_echoed={} players={} local_player_id={:?}",
                    client.is_connected(),
                    state_data_seen,
                    joined,
                    chat_echoed,
                    players,
                    client.local_player_id()
                );
                client.disconnect();
                return ExitCode::SUCCESS;
            }
        }

        std::thread::sleep(Duration::from_millis(10));
    }
}
