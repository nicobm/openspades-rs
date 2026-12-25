//! Coordinate conversion helpers between stock Ace of Spades (Z-down) and
//! OpenSpades RS's internal Z-up world convention.
//!
//! Stock AoS / piqueserver 0.75 places the sky at `z = 0` and water at
//! `z = 63` (depth `MAP_HEIGHT = 64`). OpenSpades RS flips the vertical axis
//! internally so terrain height and gravity (`-Z`) follow a Z-up basis.
//!
//! These helpers are opt-in so direct loopback tests against `osp-server`
//! (which shares the Z-up convention) remain untouched while stock-server
//! bridges can flip positions, orientations and block coordinates cleanly at
//! the network boundary.

use osp_core::math::{IntVector3, Vector3};

use crate::server::{ModeState, ServerPacket, StateData, WorldUpdateEntry};

/// Vertical extent of an Ace of Spades voxel map (`0..=63`).
pub const MAP_HEIGHT: f32 = 64.0;
pub const MAP_MAX_Z_BLOCK: i32 = 63;

/// Converts a continuous position between Z-down (stock AoS) and Z-up (port).
/// The transform is its own inverse: `z' = MAP_HEIGHT - z`.
pub fn flip_z_position(position: Vector3) -> Vector3 {
    Vector3::make(position.x, position.y, MAP_HEIGHT - position.z)
}

/// Converts a direction/orientation vector between Z-down and Z-up.
/// The transform is its own inverse: `z' = -z`.
pub fn flip_z_direction(direction: Vector3) -> Vector3 {
    Vector3::make(direction.x, direction.y, -direction.z)
}

/// Converts a voxel block coordinate between Z-down (`0..=63`) and Z-up.
/// The transform is its own inverse: `z' = 63 - z`.
pub fn flip_z_block(block: IntVector3) -> IntVector3 {
    IntVector3::make(block.x, block.y, MAP_MAX_Z_BLOCK - block.z)
}

/// Converts all spatial fields in a decoded [`ServerPacket`] between Z-down
/// and Z-up.
pub fn flip_server_packet_z(packet: ServerPacket) -> ServerPacket {
    match packet {
        ServerPacket::Position(pos) => ServerPacket::Position(flip_z_position(pos)),
        ServerPacket::Orientation(dir) => ServerPacket::Orientation(flip_z_direction(dir)),
        ServerPacket::WorldUpdate(entries) => ServerPacket::WorldUpdate(
            entries
                .into_iter()
                .map(|entry| {
                    if entry.position == Vector3::zero() && entry.front == Vector3::zero() {
                        entry
                    } else {
                        WorldUpdateEntry {
                            player_id: entry.player_id,
                            position: flip_z_position(entry.position),
                            front: flip_z_direction(entry.front),
                        }
                    }
                })
                .collect(),
        ),
        ServerPacket::SetHp {
            hp,
            hurt_type,
            hurt_pos,
        } => ServerPacket::SetHp {
            hp,
            hurt_type,
            hurt_pos: flip_z_position(hurt_pos),
        },
        ServerPacket::Grenade {
            player_id,
            fuse,
            position,
            velocity,
        } => ServerPacket::Grenade {
            player_id,
            fuse,
            position: flip_z_position(position),
            velocity: flip_z_direction(velocity),
        },
        ServerPacket::CreatePlayer {
            player_id,
            weapon,
            team,
            position,
            name,
        } => ServerPacket::CreatePlayer {
            player_id,
            weapon,
            team,
            position: flip_z_position(position),
            name,
        },
        ServerPacket::BlockAction {
            player_id,
            action,
            position,
        } => ServerPacket::BlockAction {
            player_id,
            action,
            position: flip_z_block(position),
        },
        ServerPacket::BlockLine {
            player_id,
            start,
            end,
        } => ServerPacket::BlockLine {
            player_id,
            start: flip_z_block(start),
            end: flip_z_block(end),
        },
        ServerPacket::StateData(state) => ServerPacket::StateData(flip_state_data_z(state)),
        ServerPacket::MoveObject {
            object_type,
            state,
            position,
        } => ServerPacket::MoveObject {
            object_type,
            state,
            position: flip_z_position(position),
        },
        ServerPacket::IntelDrop {
            player_id,
            position,
        } => ServerPacket::IntelDrop {
            player_id,
            position: flip_z_position(position),
        },
        other => other,
    }
}

fn flip_state_data_z(mut state: StateData) -> StateData {
    state.mode = match state.mode {
        ModeState::Ctf(mut ctf) => {
            ctf.flag_pos[0] = flip_z_position(ctf.flag_pos[0]);
            ctf.flag_pos[1] = flip_z_position(ctf.flag_pos[1]);
            ctf.base_pos[0] = flip_z_position(ctf.base_pos[0]);
            ctf.base_pos[1] = flip_z_position(ctf.base_pos[1]);
            ModeState::Ctf(ctf)
        }
        ModeState::Tc(mut territories) => {
            for territory in &mut territories {
                territory.pos = flip_z_position(territory.pos);
            }
            ModeState::Tc(territories)
        }
    };
    state
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::CtfState;

    #[test]
    fn flips_are_involutions() {
        let pos = Vector3::make(12.5, 34.0, 20.0);
        assert_eq!(flip_z_position(flip_z_position(pos)), pos);
        assert_eq!(flip_z_position(pos).z, 44.0);

        let dir = Vector3::make(0.5, -0.5, 0.25);
        assert_eq!(flip_z_direction(flip_z_direction(dir)), dir);
        assert_eq!(flip_z_direction(dir).z, -0.25);

        let block = IntVector3::make(1, 2, 0);
        assert_eq!(flip_z_block(block), IntVector3::make(1, 2, 63));
        assert_eq!(flip_z_block(flip_z_block(block)), block);
    }

    #[test]
    fn world_update_preserves_empty_slots() {
        let packet = ServerPacket::WorldUpdate(vec![
            WorldUpdateEntry {
                player_id: 0,
                position: Vector3::zero(),
                front: Vector3::zero(),
            },
            WorldUpdateEntry {
                player_id: 1,
                position: Vector3::make(10.0, 20.0, 50.0),
                front: Vector3::make(0.0, 1.0, -0.2),
            },
        ]);
        let flipped = flip_server_packet_z(packet);
        match flipped {
            ServerPacket::WorldUpdate(entries) => {
                assert_eq!(entries[0].position, Vector3::zero());
                assert_eq!(entries[0].front, Vector3::zero());
                assert_eq!(entries[1].position.z, 14.0);
                assert!((entries[1].front.z - 0.2).abs() < 1e-6);
            }
            _ => panic!("expected WorldUpdate"),
        }
    }

    #[test]
    fn state_data_ctf_flips_flags_and_bases() {
        use crate::server::TeamState;

        let state = StateData {
            player_id: 0,
            fog_color: IntVector3::default(),
            teams: [
                TeamState {
                    color: IntVector3::default(),
                    name: "Blue".to_owned(),
                },
                TeamState {
                    color: IntVector3::default(),
                    name: "Green".to_owned(),
                },
            ],
            mode: ModeState::Ctf(CtfState {
                scores: [0, 0],
                capture_limit: 10,
                has_intel: [false, false],
                carriers: [0, 0],
                flag_pos: [
                    Vector3::make(1.0, 2.0, 60.0),
                    Vector3::make(3.0, 4.0, 58.0),
                ],
                base_pos: [
                    Vector3::make(5.0, 6.0, 59.0),
                    Vector3::make(7.0, 8.0, 57.0),
                ],
            }),
        };
        match flip_server_packet_z(ServerPacket::StateData(state)) {
            ServerPacket::StateData(flipped) => match flipped.mode {
                ModeState::Ctf(ctf) => {
                    assert_eq!(ctf.flag_pos[0].z, 4.0);
                    assert_eq!(ctf.flag_pos[1].z, 6.0);
                    assert_eq!(ctf.base_pos[0].z, 5.0);
                    assert_eq!(ctf.base_pos[1].z, 7.0);
                }
                _ => panic!("expected CTF"),
            },
            _ => panic!("expected StateData"),
        }
    }
}
