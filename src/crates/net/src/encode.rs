//! Server→client packet encoder.
//!
//! The inverse of [`crate::server::decode`]. Every variant produced by the
//! authoritative server is encoded with the layouts from the 0.75 protocol
//! (`pyspades/contained.pyx` and `NetClient.cpp`) so a stock client and the
//! Rust [`crate::NetClient`] can consume the result.
//!
//! The encoder is intentionally a pure function so it can be round-tripped
//! against the decoder in tests.

use osp_client::PlayerInput;
use osp_core::server_address::ProtocolVersion;

use crate::protocol::{PacketType, PacketWriter};
use crate::server::{ModeState, ServerPacket};

/// Encodes one server packet.
pub fn encode(packet: &ServerPacket, protocol: ProtocolVersion) -> Vec<u8> {
    match packet {
        ServerPacket::Position(position) => {
            let mut w = PacketWriter::new(PacketType::PositionData);
            w.vector3(*position);
            w.into_inner()
        }
        ServerPacket::Orientation(front) => {
            let mut w = PacketWriter::new(PacketType::OrientationData);
            w.vector3(*front);
            w.into_inner()
        }
        ServerPacket::WorldUpdate(entries) => {
            let mut w = PacketWriter::new(PacketType::WorldUpdate);
            for entry in entries {
                if protocol == ProtocolVersion::V076 {
                    w.u8(entry.player_id);
                }
                w.vector3(entry.position).vector3(entry.front);
            }
            w.into_inner()
        }
        ServerPacket::Input { player_id, input } => {
            let mut w = PacketWriter::new(PacketType::InputData);
            w.u8(*player_id).u8(player_input_bits(*input));
            w.into_inner()
        }
        ServerPacket::WeaponInput { player_id, input } => {
            let mut w = PacketWriter::new(PacketType::WeaponInput);
            w.u8(*player_id).u8(weapon_input_bits(*input));
            w.into_inner()
        }
        ServerPacket::SetHp {
            hp,
            hurt_type,
            hurt_pos,
        } => {
            let mut w = PacketWriter::new(PacketType::HitPacket);
            w.u8(*hp).u8(*hurt_type).vector3(*hurt_pos);
            w.into_inner()
        }
        ServerPacket::Grenade {
            player_id,
            fuse,
            position,
            velocity,
        } => {
            let mut w = PacketWriter::new(PacketType::GrenadePacket);
            w.u8(*player_id)
                .f32(*fuse)
                .vector3(*position)
                .vector3(*velocity);
            w.into_inner()
        }
        ServerPacket::SetTool { player_id, tool } => {
            let mut w = PacketWriter::new(PacketType::SetTool);
            w.u8(*player_id).u8(*tool as u8);
            w.into_inner()
        }
        ServerPacket::SetColour { player_id, color } => {
            let mut w = PacketWriter::new(PacketType::SetColour);
            w.u8(*player_id).color(*color);
            w.into_inner()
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
            let mut w = PacketWriter::new(PacketType::ExistingPlayer);
            w.u8(*player_id)
                .u8(*team)
                .u8(*weapon)
                .u8(*tool as u8)
                .u32(*kills)
                .color(*color)
                .string(name);
            w.into_inner()
        }
        ServerPacket::CreatePlayer {
            player_id,
            weapon,
            team,
            position,
            name,
        } => {
            // The client subtracts two from the encoded Z (`CreatePlayer`
            // positions are eye-relative on the wire), so add it here.
            let mut position = *position;
            position.z += 2.0;
            let mut w = PacketWriter::new(PacketType::CreatePlayer);
            w.u8(*player_id)
                .u8(*weapon)
                .u8(*team)
                .vector3(position)
                .string(name);
            w.into_inner()
        }
        ServerPacket::BlockAction {
            player_id,
            action,
            position,
        } => {
            let mut w = PacketWriter::new(PacketType::BlockAction);
            w.u8(*player_id).u8(*action).int_vector3(*position);
            w.into_inner()
        }
        ServerPacket::BlockLine {
            player_id,
            start,
            end,
        } => {
            let mut w = PacketWriter::new(PacketType::BlockLine);
            w.u8(*player_id).int_vector3(*start).int_vector3(*end);
            w.into_inner()
        }
        ServerPacket::MoveObject {
            object_type,
            state,
            position,
        } => {
            let mut w = PacketWriter::new(PacketType::MoveObject);
            w.u8(*object_type).u8(*state).vector3(*position);
            w.into_inner()
        }
        ServerPacket::StateData(state) => {
            let mut w = PacketWriter::new(PacketType::StateData);
            w.u8(state.player_id)
                .color(state.fog_color)
                .color(state.teams[0].color)
                .color(state.teams[1].color)
                .fixed_string(&state.teams[0].name, 10)
                .fixed_string(&state.teams[1].name, 10);
            match &state.mode {
                ModeState::Ctf(ctf) => {
                    w.u8(0)
                        .u8(ctf.scores[0])
                        .u8(ctf.scores[1])
                        .u8(ctf.capture_limit)
                        .u8(u8::from(ctf.has_intel[0]) | (u8::from(ctf.has_intel[1]) << 1));
                    // `decode` reads the flags for team 1 first, then team 2
                    // (`has_intel[1]` -> carrier + 11 bytes, else flag pos).
                    if ctf.has_intel[1] {
                        w.u8(ctf.carriers[0]);
                        w.bytes(&[0u8; 11]);
                    } else {
                        w.vector3(ctf.flag_pos[0]);
                    }
                    if ctf.has_intel[0] {
                        w.u8(ctf.carriers[1]);
                        w.bytes(&[0u8; 11]);
                    } else {
                        w.vector3(ctf.flag_pos[1]);
                    }
                    w.vector3(ctf.base_pos[0]).vector3(ctf.base_pos[1]);
                }
                ModeState::Tc(territories) => {
                    w.u8(1).u8(territories.len() as u8);
                    for territory in territories {
                        w.vector3(territory.pos).u8(territory.owner);
                    }
                }
            }
            w.into_inner()
        }
        ServerPacket::KillAction {
            victim,
            killer,
            kill_type,
            respawn_time,
        } => {
            let mut w = PacketWriter::new(PacketType::KillAction);
            w.u8(*victim).u8(*killer).u8(*kill_type).u8(*respawn_time);
            w.into_inner()
        }
        ServerPacket::Chat {
            player_id,
            chat_type,
            text,
        } => {
            let mut w = PacketWriter::new(PacketType::ChatMessage);
            w.u8(*player_id).u8(*chat_type).string(text).u8(0);
            w.into_inner()
        }
        ServerPacket::MapStart { size } => {
            let mut w = PacketWriter::new(PacketType::MapStart);
            w.u32(*size);
            w.into_inner()
        }
        ServerPacket::MapChunk(data) => {
            let mut w = PacketWriter::new(PacketType::MapChunk);
            w.bytes(data);
            w.into_inner()
        }
        ServerPacket::PlayerLeft { player_id } => {
            let mut w = PacketWriter::new(PacketType::PlayerLeft);
            w.u8(*player_id);
            w.into_inner()
        }
        ServerPacket::TerritoryCapture {
            territory_id,
            winning,
            state,
        } => {
            let mut w = PacketWriter::new(PacketType::TerritoryCapture);
            w.u8(*territory_id).u8(u8::from(*winning)).u8(*state);
            w.into_inner()
        }
        ServerPacket::ProgressBar {
            territory_id,
            capturing_team,
            rate,
            progress,
        } => {
            let mut w = PacketWriter::new(PacketType::ProgressBar);
            w.u8(*territory_id)
                .u8(*capturing_team)
                .u8(*rate as u8)
                .f32(*progress);
            w.into_inner()
        }
        ServerPacket::IntelCapture { player_id, winning } => {
            let mut w = PacketWriter::new(PacketType::IntelCapture);
            w.u8(*player_id).u8(u8::from(*winning));
            w.into_inner()
        }
        ServerPacket::IntelPickup { player_id } => {
            let mut w = PacketWriter::new(PacketType::IntelPickup);
            w.u8(*player_id);
            w.into_inner()
        }
        ServerPacket::IntelDrop {
            player_id,
            position,
        } => {
            let mut w = PacketWriter::new(PacketType::IntelDrop);
            w.u8(*player_id).vector3(*position);
            w.into_inner()
        }
        ServerPacket::Restock => PacketWriter::new(PacketType::Restock).into_inner(),
        ServerPacket::FogColour(color) => {
            // `decode` skips one byte and then reads the three color bytes.
            let mut w = PacketWriter::new(PacketType::FogColour);
            w.u8(0).color(*color);
            w.into_inner()
        }
        ServerPacket::WeaponReload {
            player_id,
            clip,
            stock,
        } => {
            let mut w = PacketWriter::new(PacketType::WeaponReload);
            w.u8(*player_id).u8(*clip).u8(*stock);
            w.into_inner()
        }
        ServerPacket::ChangeTeam { player_id, team } => {
            let mut w = PacketWriter::new(PacketType::ChangeTeam);
            w.u8(*player_id).u8(*team);
            w.into_inner()
        }
        ServerPacket::ChangeWeapon { player_id, weapon } => {
            let mut w = PacketWriter::new(PacketType::ChangeWeapon);
            w.u8(*player_id).u8(*weapon);
            w.into_inner()
        }
        ServerPacket::HandshakeInit { challenge } => {
            let mut w = PacketWriter::new(PacketType::MapCached);
            w.u32(*challenge);
            w.into_inner()
        }
        ServerPacket::ExtensionInfo(extensions) => {
            let mut w = PacketWriter::new(PacketType::ExtensionInfo);
            w.u8(extensions.len() as u8);
            for &(id, version) in extensions {
                w.u8(id).u8(version);
            }
            w.into_inner()
        }
        ServerPacket::VersionGet { properties } => {
            let mut w = PacketWriter::new(PacketType::VersionGet);
            w.bytes(properties);
            w.into_inner()
        }
        ServerPacket::Unknown(byte) => vec![*byte],
    }
}

fn player_input_bits(input: PlayerInput) -> u8 {
    let mut bits = 0u8;
    if input.move_forward {
        bits |= 1 << 0;
    }
    if input.move_backward {
        bits |= 1 << 1;
    }
    if input.move_left {
        bits |= 1 << 2;
    }
    if input.move_right {
        bits |= 1 << 3;
    }
    if input.jump {
        bits |= 1 << 4;
    }
    if input.crouch {
        bits |= 1 << 5;
    }
    if input.sneak {
        bits |= 1 << 6;
    }
    if input.sprint {
        bits |= 1 << 7;
    }
    bits
}

fn weapon_input_bits(input: osp_client::WeaponInput) -> u8 {
    let mut bits = 0u8;
    if input.primary {
        bits |= 1 << 0;
    }
    if input.secondary {
        bits |= 1 << 1;
    }
    bits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::{
        CtfState, StateData, TcTerritoryState, TeamState, WorldUpdateEntry, decode,
    };
    use osp_client::ToolType;
    use osp_client::{PlayerInput, WeaponInput};
    use osp_core::math::{IntVector3, Vector3};

    fn roundtrip(packet: ServerPacket) {
        let bytes = encode(&packet, ProtocolVersion::V075);
        let decoded = decode(&bytes, ProtocolVersion::V075, 128).unwrap();
        assert_eq!(decoded, packet, "round trip failed for {packet:?}");
    }

    fn state_data() -> StateData {
        StateData {
            player_id: 3,
            fog_color: IntVector3::make(1, 2, 3),
            teams: [
                TeamState {
                    color: IntVector3::make(10, 20, 30),
                    name: "Blue".to_owned(),
                },
                TeamState {
                    color: IntVector3::make(40, 50, 60),
                    name: "Green".to_owned(),
                },
            ],
            mode: ModeState::Ctf(CtfState {
                scores: [2, 3],
                capture_limit: 10,
                has_intel: [false, false],
                carriers: [0, 0],
                flag_pos: [Vector3::make(1.0, 2.0, 3.0), Vector3::make(4.0, 5.0, 6.0)],
                base_pos: [
                    Vector3::make(7.0, 8.0, 9.0),
                    Vector3::make(10.0, 11.0, 12.0),
                ],
            }),
        }
    }

    #[test]
    fn movement_and_player_packets_roundtrip() {
        roundtrip(ServerPacket::Position(Vector3::make(1.0, 2.0, 3.0)));
        roundtrip(ServerPacket::Orientation(Vector3::make(0.5, 0.0, 0.5)));
        roundtrip(ServerPacket::WorldUpdate(vec![
            WorldUpdateEntry {
                player_id: 0,
                position: Vector3::make(1.0, 2.0, 3.0),
                front: Vector3::make(0.0, 0.0, 1.0),
            },
            WorldUpdateEntry {
                player_id: 1,
                position: Vector3::make(4.0, 5.0, 6.0),
                front: Vector3::make(1.0, 0.0, 0.0),
            },
        ]));
        roundtrip(ServerPacket::Input {
            player_id: 1,
            input: PlayerInput {
                move_forward: true,
                jump: true,
                sprint: true,
                ..Default::default()
            },
        });
        roundtrip(ServerPacket::WeaponInput {
            player_id: 1,
            input: WeaponInput {
                primary: true,
                secondary: false,
            },
        });
        roundtrip(ServerPacket::SetHp {
            hp: 66,
            hurt_type: 1,
            hurt_pos: Vector3::make(1.0, 2.0, 3.0),
        });
        roundtrip(ServerPacket::Grenade {
            player_id: 2,
            fuse: 1.5,
            position: Vector3::make(4.0, 5.0, 6.0),
            velocity: Vector3::make(0.5, 0.0, -0.5),
        });
        roundtrip(ServerPacket::SetTool {
            player_id: 2,
            tool: ToolType::Block,
        });
        roundtrip(ServerPacket::SetColour {
            player_id: 2,
            color: IntVector3::make(1, 2, 3),
        });
        roundtrip(ServerPacket::WeaponReload {
            player_id: 2,
            clip: 10,
            stock: 20,
        });
        roundtrip(ServerPacket::ChangeTeam {
            player_id: 2,
            team: 1,
        });
        roundtrip(ServerPacket::ChangeWeapon {
            player_id: 2,
            weapon: 2,
        });
    }

    #[test]
    fn player_creation_roundtrip() {
        roundtrip(ServerPacket::ExistingPlayer {
            player_id: 4,
            team: 1,
            weapon: 2,
            tool: ToolType::Weapon,
            kills: 7,
            color: IntVector3::make(3, 4, 5),
            name: "bob".to_owned(),
        });
        roundtrip(ServerPacket::CreatePlayer {
            player_id: 4,
            weapon: 1,
            team: 0,
            position: Vector3::make(10.0, 20.0, -2.26),
            name: "alice".to_owned(),
        });
        roundtrip(ServerPacket::BlockAction {
            player_id: 4,
            action: 1,
            position: IntVector3::make(-1, 2, 3),
        });
        roundtrip(ServerPacket::BlockLine {
            player_id: 4,
            start: IntVector3::make(1, 2, 3),
            end: IntVector3::make(4, 5, 6),
        });
        roundtrip(ServerPacket::MoveObject {
            object_type: 1,
            state: 0,
            position: Vector3::make(1.0, 2.0, 3.0),
        });
    }

    #[test]
    fn state_and_events_roundtrip() {
        roundtrip(ServerPacket::StateData(state_data()));

        let mut tc = state_data();
        tc.mode = ModeState::Tc(vec![
            TcTerritoryState {
                pos: Vector3::make(1.0, 2.0, 3.0),
                owner: 0,
            },
            TcTerritoryState {
                pos: Vector3::make(4.0, 5.0, 6.0),
                owner: 2,
            },
        ]);
        roundtrip(ServerPacket::StateData(tc));

        roundtrip(ServerPacket::KillAction {
            victim: 1,
            killer: 2,
            kill_type: 1,
            respawn_time: 5,
        });
        roundtrip(ServerPacket::Chat {
            player_id: 1,
            chat_type: 0,
            text: "gg".to_owned(),
        });
        roundtrip(ServerPacket::MapStart { size: 1234 });
        roundtrip(ServerPacket::MapChunk(vec![1, 2, 3, 4]));
        roundtrip(ServerPacket::PlayerLeft { player_id: 1 });
        roundtrip(ServerPacket::TerritoryCapture {
            territory_id: 1,
            winning: true,
            state: 0,
        });
        roundtrip(ServerPacket::ProgressBar {
            territory_id: 1,
            capturing_team: 0,
            rate: -1,
            progress: 0.25,
        });
        roundtrip(ServerPacket::IntelCapture {
            player_id: 1,
            winning: false,
        });
        roundtrip(ServerPacket::IntelPickup { player_id: 1 });
        roundtrip(ServerPacket::IntelDrop {
            player_id: 1,
            position: Vector3::make(1.0, 2.0, 3.0),
        });
        roundtrip(ServerPacket::Restock);
        roundtrip(ServerPacket::FogColour(IntVector3::make(10, 20, 30)));
        roundtrip(ServerPacket::HandshakeInit { challenge: 42 });
        roundtrip(ServerPacket::ExtensionInfo(vec![(192, 1), (193, 1)]));
        roundtrip(ServerPacket::VersionGet {
            properties: vec![1, 2, 3],
        });
    }

    #[test]
    fn v076_world_update_includes_player_ids() {
        let packet = ServerPacket::WorldUpdate(vec![WorldUpdateEntry {
            player_id: 7,
            position: Vector3::make(1.0, 2.0, 3.0),
            front: Vector3::make(0.0, 0.0, 1.0),
        }]);
        let bytes = encode(&packet, ProtocolVersion::V076);
        let decoded = decode(&bytes, ProtocolVersion::V076, 128).unwrap();
        assert_eq!(decoded, packet);
    }
}
