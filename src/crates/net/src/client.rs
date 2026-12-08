//! Client→server packet builders (`NetClient::Send*` in the C++ tree).

use osp_client::physics::{BlockActionType, HitType, WeaponType};
use osp_client::{PlayerInput, ToolType, WeaponInput};
use osp_core::math::{IntVector3, Vector3};

use crate::protocol::{PacketType, PacketWriter};

pub fn join(
    team: u8,
    weapon: WeaponType,
    name: &str,
    kills: u32,
    color: IntVector3,
) -> Vec<u8> {
    let mut w = PacketWriter::new(PacketType::ExistingPlayer);
    w.u8(0) // player id; ignored
        .u8(team)
        .u8(weapon as u8)
        .u8(ToolType::Weapon as u8)
        .u32(kills)
        .color(color)
        .fixed_string(name, 16);
    w.into_inner()
}

pub fn position(position: Vector3) -> Vec<u8> {
    let mut w = PacketWriter::new(PacketType::PositionData);
    w.vector3(position);
    w.into_inner()
}

pub fn orientation(front: Vector3) -> Vec<u8> {
    let mut w = PacketWriter::new(PacketType::OrientationData);
    w.vector3(front);
    w.into_inner()
}

pub fn player_input(player_id: u8, input: PlayerInput) -> Vec<u8> {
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
    let mut w = PacketWriter::new(PacketType::InputData);
    w.u8(player_id).u8(bits);
    w.into_inner()
}

pub fn weapon_input(player_id: u8, input: WeaponInput) -> Vec<u8> {
    let mut bits = 0u8;
    if input.primary {
        bits |= 1 << 0;
    }
    if input.secondary {
        bits |= 1 << 1;
    }
    let mut w = PacketWriter::new(PacketType::WeaponInput);
    w.u8(player_id).u8(bits);
    w.into_inner()
}

pub fn block_action(player_id: u8, pos: IntVector3, action: BlockActionType) -> Vec<u8> {
    let mut w = PacketWriter::new(PacketType::BlockAction);
    w.u8(player_id)
        .u8(action as u8)
        .u32(pos.x as u32)
        .u32(pos.y as u32)
        .u32(pos.z as u32);
    w.into_inner()
}

pub fn block_line(player_id: u8, start: IntVector3, end: IntVector3) -> Vec<u8> {
    let mut w = PacketWriter::new(PacketType::BlockLine);
    w.u8(player_id)
        .u32(start.x as u32)
        .u32(start.y as u32)
        .u32(start.z as u32)
        .u32(end.x as u32)
        .u32(end.y as u32)
        .u32(end.z as u32);
    w.into_inner()
}

pub fn weapon_reload(player_id: u8) -> Vec<u8> {
    let mut w = PacketWriter::new(PacketType::WeaponReload);
    // The client sends 255/255 so the echoed packet is not mistaken for a
    // completed reload.
    w.u8(player_id).u8(255).u8(255);
    w.into_inner()
}

pub fn held_block_color(player_id: u8, color: IntVector3) -> Vec<u8> {
    let mut w = PacketWriter::new(PacketType::SetColour);
    w.u8(player_id).color(color);
    w.into_inner()
}

pub fn tool(player_id: u8, tool: ToolType) -> Vec<u8> {
    let mut w = PacketWriter::new(PacketType::SetTool);
    w.u8(player_id).u8(tool as u8);
    w.into_inner()
}

pub fn grenade(player_id: u8, fuse: f32, position: Vector3, velocity: Vector3) -> Vec<u8> {
    let mut w = PacketWriter::new(PacketType::GrenadePacket);
    w.u8(player_id).f32(fuse).vector3(position).vector3(velocity);
    w.into_inner()
}

pub fn hit(target_player_id: u8, hit_type: HitType) -> Vec<u8> {
    // The wire values differ from the Rust enum: Block is 4 in the enum but is
    // never sent, and Melee is wire value 4.
    let wire = match hit_type {
        HitType::Torso => 0,
        HitType::Head => 1,
        HitType::Arms => 2,
        HitType::Legs => 3,
        HitType::Melee => 4,
        HitType::Block => 4,
    };
    let mut w = PacketWriter::new(PacketType::HitPacket);
    w.u8(target_player_id).u8(wire);
    w.into_inner()
}

pub fn chat(player_id: u8, text: &str, global: bool) -> Vec<u8> {
    let mut w = PacketWriter::new(PacketType::ChatMessage);
    w.u8(player_id)
        .u8(if global { 0 } else { 1 })
        .string(text)
        .u8(0);
    w.into_inner()
}

pub fn change_weapon(player_id: u8, weapon: WeaponType) -> Vec<u8> {
    let mut w = PacketWriter::new(PacketType::ChangeWeapon);
    w.u8(player_id).u8(weapon as u8);
    w.into_inner()
}

pub fn change_team(player_id: u8, team: u8) -> Vec<u8> {
    let mut w = PacketWriter::new(PacketType::ChangeTeam);
    w.u8(player_id).u8(team);
    w.into_inner()
}

pub fn handshake_return(challenge: u32) -> Vec<u8> {
    let mut w = PacketWriter::new(PacketType::HandShakeReturn);
    w.u32(challenge);
    w.into_inner()
}

pub fn version(major: u8, minor: u8, revision: u8, info: &str) -> Vec<u8> {
    let mut w = PacketWriter::new(PacketType::VersionSend);
    w.u8(b'o').u8(major).u8(minor).u8(revision).string(info);
    w.into_inner()
}

pub fn extension_info(extensions: &[(u8, u8)]) -> Vec<u8> {
    let mut w = PacketWriter::new(PacketType::ExtensionInfo);
    w.u8(extensions.len() as u8);
    for &(id, version) in extensions {
        w.u8(id).u8(version);
    }
    w.into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_bits_match_the_original() {
        let input = PlayerInput {
            move_forward: true,
            move_backward: false,
            move_left: true,
            move_right: false,
            jump: true,
            crouch: false,
            sneak: true,
            sprint: false,
        };
        let packet = player_input(7, input);
        assert_eq!(packet[0], PacketType::InputData as u8);
        assert_eq!(packet[1], 7);
        assert_eq!(packet[2], 0b0101_0101);
    }

    #[test]
    fn join_layout() {
        let packet = join(
            1,
            WeaponType::Smg,
            "player",
            12,
            IntVector3::make(10, 20, 30),
        );
        assert_eq!(packet[0], PacketType::ExistingPlayer as u8);
        assert_eq!(&packet[1..5], &[0, 1, 1, 2]);
        assert_eq!(&packet[5..9], &12u32.to_le_bytes());
        assert_eq!(&packet[9..12], &[30, 20, 10]);
        assert_eq!(&packet[12..18], b"player");
        assert_eq!(&packet[18..28], &[0u8; 10]);
    }

    #[test]
    fn block_action_wraps_negative_coordinates() {
        let packet = block_action(
            3,
            IntVector3::make(-1, 2, 3),
            BlockActionType::Dig,
        );
        assert_eq!(&packet[1..3], &[3, 2]);
        assert_eq!(&packet[3..7], &(-1i32 as u32).to_le_bytes());
    }

    #[test]
    fn melee_hit_uses_wire_value_four() {
        let packet = hit(2, HitType::Melee);
        assert_eq!(packet, vec![PacketType::HitPacket as u8, 2, 4]);
    }

    #[test]
    fn chat_is_null_terminated() {
        let packet = chat(1, "gg", true);
        assert_eq!(packet[0], PacketType::ChatMessage as u8);
        assert_eq!(&packet[1..3], &[1, 0]);
        assert_eq!(&packet[3..], b"gg\x00");
    }

    #[test]
    fn extensions_have_count_and_pairs() {
        let packet = extension_info(&[(192, 1), (60, 2)]);
        assert_eq!(packet, vec![PacketType::ExtensionInfo as u8, 2, 192, 1, 60, 2]);
    }
}
