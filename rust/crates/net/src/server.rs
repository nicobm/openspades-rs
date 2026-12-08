//! Server→client packet decoder (`NetClient::HandleGamePacket` /
//! `HandleHandshakePackets` in the C++ tree).
//!
//! Decoding is kept separate from applying the packet to a `World`, so it can
//! be unit-tested with byte fixtures and reused by the ENet client.

use osp_client::{PlayerInput, ToolType, WeaponInput};
use osp_core::error::{CoreError, CoreResult};
use osp_core::math::{IntVector3, Vector3};
use osp_core::server_address::ProtocolVersion;

use crate::protocol::{PacketReader, PacketType};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldUpdateEntry {
    pub player_id: u8,
    pub position: Vector3,
    pub front: Vector3,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TeamState {
    pub color: IntVector3,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CtfState {
    pub scores: [u8; 2],
    pub capture_limit: u8,
    pub has_intel: [bool; 2],
    pub carriers: [u8; 2],
    pub flag_pos: [Vector3; 2],
    pub base_pos: [Vector3; 2],
}

#[derive(Debug, Clone, PartialEq)]
pub struct TcTerritoryState {
    pub pos: Vector3,
    pub owner: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ModeState {
    Ctf(CtfState),
    Tc(Vec<TcTerritoryState>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct StateData {
    pub player_id: u8,
    pub fog_color: IntVector3,
    pub teams: [TeamState; 2],
    pub mode: ModeState,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ServerPacket {
    Position(Vector3),
    Orientation(Vector3),
    WorldUpdate(Vec<WorldUpdateEntry>),
    Input { player_id: u8, input: PlayerInput },
    WeaponInput { player_id: u8, input: WeaponInput },
    /// `SetHp`: `hurt_type` is 0 for fall, 1 for weapon.
    SetHp { hp: u8, hurt_type: u8, hurt_pos: Vector3 },
    Grenade { player_id: u8, fuse: f32, position: Vector3, velocity: Vector3 },
    SetTool { player_id: u8, tool: ToolType },
    SetColour { player_id: u8, color: IntVector3 },
    ExistingPlayer {
        player_id: u8,
        team: u8,
        weapon: u8,
        tool: ToolType,
        kills: u32,
        color: IntVector3,
        name: String,
    },
    CreatePlayer {
        player_id: u8,
        weapon: u8,
        team: u8,
        position: Vector3,
        name: String,
    },
    BlockAction { player_id: u8, action: u8, position: IntVector3 },
    BlockLine { player_id: u8, start: IntVector3, end: IntVector3 },
    MoveObject { object_type: u8, state: u8, position: Vector3 },
    StateData(StateData),
    KillAction { victim: u8, killer: u8, kill_type: u8, respawn_time: u8 },
    Chat { player_id: u8, chat_type: u8, text: String },
    MapStart { size: u32 },
    MapChunk(Vec<u8>),
    PlayerLeft { player_id: u8 },
    TerritoryCapture { territory_id: u8, winning: bool, state: u8 },
    ProgressBar { territory_id: u8, capturing_team: u8, rate: i8, progress: f32 },
    IntelCapture { player_id: u8, winning: bool },
    IntelPickup { player_id: u8 },
    IntelDrop { player_id: u8, position: Vector3 },
    Restock,
    FogColour(IntVector3),
    WeaponReload { player_id: u8, clip: u8, stock: u8 },
    ChangeTeam { player_id: u8, team: u8 },
    ChangeWeapon { player_id: u8, weapon: u8 },
    HandshakeInit { challenge: u32 },
    ExtensionInfo(Vec<(u8, u8)>),
    VersionGet { properties: Vec<u8> },
    Unknown(u8),
}

fn err(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

fn check_player(player_id: u8, max_slots: usize) -> CoreResult<u8> {
    if player_id as usize >= max_slots {
        return Err(err(format!(
            "Invalid player number {player_id} received (max {max_slots})"
        )));
    }
    Ok(player_id)
}

fn tool_from_byte(byte: u8) -> CoreResult<ToolType> {
    Ok(match byte {
        0 => ToolType::Spade,
        1 => ToolType::Block,
        2 => ToolType::Weapon,
        3 => ToolType::Grenade,
        other => return Err(err(format!("Received invalid tool type: {other}"))),
    })
}

/// Decodes one server packet. `max_slots` is `GameProperties::max_num_player_slots`.
pub fn decode(
    data: &[u8],
    protocol: ProtocolVersion,
    max_slots: usize,
) -> CoreResult<ServerPacket> {
    let mut r = PacketReader::new(data)?;
    let packet_type = r.type_byte();

    Ok(match packet_type {
        0 => ServerPacket::Position(r.vector3()?),
        1 => ServerPacket::Orientation(r.vector3()?),
        2 => {
            let bytes_per_entry = if protocol == ProtocolVersion::V076 {
                25
            } else {
                24
            };
            let remaining = r.remaining();
            if remaining % bytes_per_entry != 0 {
                return Err(err("WorldUpdate has a trailing partial entry"));
            }
            let mut entries = Vec::with_capacity(remaining / bytes_per_entry);
            while r.remaining() > 0 {
                let index = if protocol == ProtocolVersion::V076 {
                    check_player(r.u8()?, max_slots)?
                } else {
                    entries.len() as u8
                };
                let position = r.vector3()?;
                let front = r.vector3()?;
                entries.push(WorldUpdateEntry {
                    player_id: index,
                    position,
                    front,
                });
            }
            ServerPacket::WorldUpdate(entries)
        }
        3 => {
            let player_id = check_player(r.u8()?, max_slots)?;
            let bits = r.u8()?;
            ServerPacket::Input {
                player_id,
                input: parse_player_input(bits),
            }
        }
        4 => {
            let player_id = check_player(r.u8()?, max_slots)?;
            let bits = r.u8()?;
            ServerPacket::WeaponInput {
                player_id,
                input: parse_weapon_input(bits),
            }
        }
        5 => ServerPacket::SetHp {
            hp: r.u8()?,
            hurt_type: r.u8()?,
            hurt_pos: r.vector3()?,
        },
        6 => ServerPacket::Grenade {
            player_id: check_player(r.u8()?, max_slots)?,
            fuse: r.f32()?,
            position: r.vector3()?,
            velocity: r.vector3()?,
        },
        7 => ServerPacket::SetTool {
            player_id: check_player(r.u8()?, max_slots)?,
            tool: tool_from_byte(r.u8()?)?,
        },
        8 => ServerPacket::SetColour {
            player_id: check_player(r.u8()?, max_slots)?,
            color: r.color()?,
        },
        9 => {
            let player_id = check_player(r.u8()?, max_slots)?;
            let team = r.u8()?;
            let weapon = r.u8()?;
            let tool = tool_from_byte(r.u8()?)?;
            let kills = r.u32()?;
            let color = r.color()?;
            let name = r.remaining_string();
            ServerPacket::ExistingPlayer {
                player_id,
                team,
                weapon,
                tool,
                kills,
                color,
                name,
            }
        }
        10 => return Err(err("Unexpected: received Short Player Data")),
        11 => ServerPacket::MoveObject {
            object_type: r.u8()?,
            state: r.u8()?,
            position: r.vector3()?,
        },
        12 => {
            let player_id = check_player(r.u8()?, max_slots)?;
            let weapon = r.u8()?;
            let team = r.u8()?;
            let mut position = r.vector3()?;
            position.z -= 2.0;
            let name = r.remaining_string();
            ServerPacket::CreatePlayer {
                player_id,
                weapon,
                team,
                position,
                name,
            }
        }
        13 => ServerPacket::BlockAction {
            player_id: check_player(r.u8()?, max_slots)?,
            action: r.u8()?,
            position: r.int_vector3()?,
        },
        14 => ServerPacket::BlockLine {
            player_id: check_player(r.u8()?, max_slots)?,
            start: r.int_vector3()?,
            end: r.int_vector3()?,
        },
        15 => ServerPacket::StateData(decode_state_data(&mut r)?),
        16 => ServerPacket::KillAction {
            victim: check_player(r.u8()?, max_slots)?,
            killer: check_player(r.u8()?, max_slots)?,
            kill_type: r.u8()?,
            respawn_time: r.u8()?,
        },
        17 => ServerPacket::Chat {
            player_id: r.u8()?,
            chat_type: r.u8()?,
            text: r.remaining_string(),
        },
        18 => ServerPacket::MapStart { size: r.u32()? },
        19 => ServerPacket::MapChunk(r.take(r.remaining())?.to_vec()),
        20 => ServerPacket::PlayerLeft {
            player_id: check_player(r.u8()?, max_slots)?,
        },
        21 => ServerPacket::TerritoryCapture {
            territory_id: r.u8()?,
            winning: r.u8()? != 0,
            state: r.u8()?,
        },
        22 => ServerPacket::ProgressBar {
            territory_id: r.u8()?,
            capturing_team: r.u8()?,
            rate: r.u8()? as i8,
            progress: r.f32()?,
        },
        23 => ServerPacket::IntelCapture {
            player_id: check_player(r.u8()?, max_slots)?,
            winning: r.u8()? != 0,
        },
        24 => ServerPacket::IntelPickup {
            player_id: check_player(r.u8()?, max_slots)?,
        },
        25 => ServerPacket::IntelDrop {
            player_id: check_player(r.u8()?, max_slots)?,
            position: r.vector3()?,
        },
        26 => ServerPacket::Restock,
        27 => {
            let _ = r.u8();
            ServerPacket::FogColour(r.color()?)
        }
        28 => ServerPacket::WeaponReload {
            player_id: check_player(r.u8()?, max_slots)?,
            clip: r.u8()?,
            stock: r.u8()?,
        },
        29 => ServerPacket::ChangeTeam {
            player_id: check_player(r.u8()?, max_slots)?,
            team: r.u8()?,
        },
        30 => ServerPacket::ChangeWeapon {
            player_id: check_player(r.u8()?, max_slots)?,
            weapon: r.u8()?,
        },
        31 => ServerPacket::HandshakeInit {
            challenge: r.u32()?,
        },
        33 => ServerPacket::VersionGet {
            properties: r.take(r.remaining())?.to_vec(),
        },
        60 => {
            let count = r.u8()? as usize;
            let mut extensions = Vec::with_capacity(count);
            for _ in 0..count {
                extensions.push((r.u8()?, r.u8()?));
            }
            ServerPacket::ExtensionInfo(extensions)
        }
        other => ServerPacket::Unknown(other),
    })
}

pub fn parse_player_input(bits: u8) -> PlayerInput {
    PlayerInput {
        move_forward: bits & 1 != 0,
        move_backward: bits & (1 << 1) != 0,
        move_left: bits & (1 << 2) != 0,
        move_right: bits & (1 << 3) != 0,
        jump: bits & (1 << 4) != 0,
        crouch: bits & (1 << 5) != 0,
        sneak: bits & (1 << 6) != 0,
        sprint: bits & (1 << 7) != 0,
    }
}

pub fn parse_weapon_input(bits: u8) -> WeaponInput {
    WeaponInput {
        primary: bits & 1 != 0,
        secondary: bits & (1 << 1) != 0,
    }
}

fn decode_state_data(r: &mut PacketReader<'_>) -> CoreResult<StateData> {
    let player_id = r.u8()?;
    let fog_color = r.color()?;
    let team_colors = [r.color()?, r.color()?];
    let team_names = [r.fixed_string(10)?, r.fixed_string(10)?];
    let teams = [
        TeamState {
            color: team_colors[0],
            name: team_names[0].clone(),
        },
        TeamState {
            color: team_colors[1],
            name: team_names[1].clone(),
        },
    ];

    let mode_byte = r.u8()?;
    let mode = if mode_byte == 0 {
        let scores = [r.u8()?, r.u8()?];
        let capture_limit = r.u8()?;
        let intel_flags = r.u8()?;
        let has_intel = [intel_flags & 1 != 0, intel_flags & 2 != 0];
        let mut carriers = [0u8; 2];
        let mut flag_pos = [Vector3::zero(); 2];
        let mut base_pos = [Vector3::zero(); 2];

        if has_intel[1] {
            carriers[0] = r.u8()?;
            r.take(11)?;
        } else {
            flag_pos[0] = r.vector3()?;
        }
        if has_intel[0] {
            carriers[1] = r.u8()?;
            r.take(11)?;
        } else {
            flag_pos[1] = r.vector3()?;
        }
        base_pos[0] = r.vector3()?;
        base_pos[1] = r.vector3()?;

        ModeState::Ctf(CtfState {
            scores,
            capture_limit,
            has_intel,
            carriers,
            flag_pos,
            base_pos,
        })
    } else {
        let count = r.u8()? as usize;
        let mut territories = Vec::with_capacity(count);
        for _ in 0..count {
            territories.push(TcTerritoryState {
                pos: r.vector3()?,
                owner: r.u8()?,
            });
        }
        ModeState::Tc(territories)
    };

    Ok(StateData {
        player_id,
        fog_color,
        teams,
        mode,
    })
}

/// Convenience for the packet type of a raw buffer.
pub fn packet_type(data: &[u8]) -> Option<PacketType> {
    data.first().and_then(|&b| PacketType::from_byte(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::PacketWriter;

    #[test]
    fn position_and_orientation() {
        let mut w = PacketWriter::new(PacketType::PositionData);
        w.vector3(Vector3::make(1.0, 2.0, 3.0));
        let packet = decode(&w.finish(), ProtocolVersion::V075, 32).unwrap();
        assert_eq!(packet, ServerPacket::Position(Vector3::make(1.0, 2.0, 3.0)));

        let mut w = PacketWriter::new(PacketType::OrientationData);
        w.vector3(Vector3::make(0.0, 0.0, 1.0));
        let packet = decode(&w.finish(), ProtocolVersion::V075, 32).unwrap();
        assert_eq!(
            packet,
            ServerPacket::Orientation(Vector3::make(0.0, 0.0, 1.0))
        );
    }

    #[test]
    fn world_update_v075_uses_entry_index() {
        let mut w = PacketWriter::new(PacketType::WorldUpdate);
        for i in 0..2 {
            w.vector3(Vector3::make(i as f32, 0.0, 1.0))
                .vector3(Vector3::make(1.0, 0.0, 0.0));
        }
        let packet = decode(&w.finish(), ProtocolVersion::V075, 32).unwrap();
        match packet {
            ServerPacket::WorldUpdate(entries) => {
                assert_eq!(entries.len(), 2);
                assert_eq!(entries[0].player_id, 0);
                assert_eq!(entries[1].player_id, 1);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn world_update_v076_has_player_id() {
        let mut w = PacketWriter::new(PacketType::WorldUpdate);
        w.u8(7)
            .vector3(Vector3::make(1.0, 2.0, 3.0))
            .vector3(Vector3::make(0.0, 0.0, 1.0));
        let packet = decode(&w.finish(), ProtocolVersion::V076, 32).unwrap();
        match packet {
            ServerPacket::WorldUpdate(entries) => assert_eq!(entries[0].player_id, 7),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn input_bits_decode() {
        let packet = decode(&[3, 0, 0b1000_0001], ProtocolVersion::V075, 32).unwrap();
        match packet {
            ServerPacket::Input { player_id, input } => {
                assert_eq!(player_id, 0);
                assert!(input.move_forward);
                assert!(input.sprint);
                assert!(!input.jump);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn existing_player_decodes_name() {
        let mut w = PacketWriter::new(PacketType::ExistingPlayer);
        w.u8(2)
            .u8(1)
            .u8(1)
            .u8(2)
            .u32(4)
            .color(IntVector3::make(1, 2, 3))
            .string("bob");
        let packet = decode(&w.finish(), ProtocolVersion::V075, 32).unwrap();
        match packet {
            ServerPacket::ExistingPlayer {
                player_id,
                team,
                weapon,
                tool,
                kills,
                color,
                name,
            } => {
                assert_eq!((player_id, team, weapon), (2, 1, 1));
                assert_eq!(tool, ToolType::Weapon);
                assert_eq!(kills, 4);
                assert_eq!(color, IntVector3::make(1, 2, 3));
                assert_eq!(name, "bob");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn create_player_subtracts_two_from_z() {
        let mut w = PacketWriter::new(PacketType::CreatePlayer);
        w.u8(0)
            .u8(0)
            .u8(0)
            .vector3(Vector3::make(1.0, 2.0, 5.0))
            .string("bob");
        let packet = decode(&w.finish(), ProtocolVersion::V075, 32).unwrap();
        match packet {
            ServerPacket::CreatePlayer { position, name, .. } => {
                assert_eq!(position.z, 3.0);
                assert_eq!(name, "bob");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn state_data_ctf() {
        let mut w = PacketWriter::new(PacketType::StateData);
        w.u8(0)
            .color(IntVector3::make(1, 2, 3))
            .color(IntVector3::make(4, 5, 6))
            .color(IntVector3::make(7, 8, 9))
            .fixed_string("blue", 10)
            .fixed_string("green", 10)
            .u8(0) // CTF
            .u8(2)
            .u8(3)
            .u8(5)
            .u8(0b00) // neither team carries the intel
            .vector3(Vector3::make(10.0, 11.0, 12.0))
            .vector3(Vector3::make(13.0, 14.0, 15.0))
            .vector3(Vector3::make(20.0, 21.0, 22.0))
            .vector3(Vector3::make(30.0, 31.0, 32.0));
        let packet = decode(&w.finish(), ProtocolVersion::V075, 32).unwrap();
        match packet {
            ServerPacket::StateData(state) => {
                assert_eq!(state.player_id, 0);
                assert_eq!(state.teams[0].name, "blue");
                assert_eq!(state.teams[1].name, "green");
                match state.mode {
                    ModeState::Ctf(ctf) => {
                        assert_eq!(ctf.scores, [2, 3]);
                        assert_eq!(ctf.capture_limit, 5);
                        assert!(!ctf.has_intel[0]);
                        assert!(!ctf.has_intel[1]);
                        assert_eq!(ctf.flag_pos[0], Vector3::make(10.0, 11.0, 12.0));
                        assert_eq!(ctf.flag_pos[1], Vector3::make(13.0, 14.0, 15.0));
                        assert_eq!(ctf.base_pos[0], Vector3::make(20.0, 21.0, 22.0));
                    }
                    other => panic!("unexpected {other:?}"),
                }
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn state_data_tc() {
        let mut w = PacketWriter::new(PacketType::StateData);
        w.u8(1)
            .color(IntVector3::make(0, 0, 0))
            .color(IntVector3::make(0, 0, 0))
            .color(IntVector3::make(0, 0, 0))
            .fixed_string("a", 10)
            .fixed_string("b", 10)
            .u8(1) // TC
            .u8(2)
            .vector3(Vector3::make(1.0, 2.0, 3.0))
            .u8(0)
            .vector3(Vector3::make(4.0, 5.0, 6.0))
            .u8(2);
        let packet = decode(&w.finish(), ProtocolVersion::V075, 32).unwrap();
        match packet {
            ServerPacket::StateData(state) => match state.mode {
                ModeState::Tc(territories) => {
                    assert_eq!(territories.len(), 2);
                    assert_eq!(territories[0].owner, 0);
                    assert_eq!(territories[1].pos, Vector3::make(4.0, 5.0, 6.0));
                }
                other => panic!("unexpected {other:?}"),
            },
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn chat_and_player_left() {
        let mut w = PacketWriter::new(PacketType::ChatMessage);
        w.u8(1).u8(0).string("gg").u8(0);
        let packet = decode(&w.finish(), ProtocolVersion::V075, 32).unwrap();
        assert_eq!(
            packet,
            ServerPacket::Chat {
                player_id: 1,
                chat_type: 0,
                text: "gg".to_owned()
            }
        );

        let packet = decode(&[20, 3], ProtocolVersion::V075, 32).unwrap();
        assert_eq!(packet, ServerPacket::PlayerLeft { player_id: 3 });
    }

    #[test]
    fn map_start_and_chunk() {
        let mut w = PacketWriter::new(PacketType::MapStart);
        w.u32(1234);
        let packet = decode(&w.finish(), ProtocolVersion::V075, 32).unwrap();
        assert_eq!(packet, ServerPacket::MapStart { size: 1234 });

        let packet = decode(&[19, 1, 2, 3], ProtocolVersion::V075, 32).unwrap();
        assert_eq!(packet, ServerPacket::MapChunk(vec![1, 2, 3]));
    }

    #[test]
    fn invalid_player_ids_are_rejected() {
        let mut w = PacketWriter::new(PacketType::SetTool);
        w.u8(40).u8(0);
        assert!(decode(&w.finish(), ProtocolVersion::V075, 32).is_err());
    }

    #[test]
    fn handshake_and_extensions() {
        let mut w = PacketWriter::new(PacketType::MapCached);
        w.u32(0x1234_5678);
        let packet = decode(&w.finish(), ProtocolVersion::V075, 32).unwrap();
        assert_eq!(
            packet,
            ServerPacket::HandshakeInit {
                challenge: 0x1234_5678
            }
        );

        let packet = decode(&[60, 2, 192, 1, 60, 2], ProtocolVersion::V075, 32).unwrap();
        assert_eq!(
            packet,
            ServerPacket::ExtensionInfo(vec![(192, 1), (60, 2)])
        );
    }
}
