//! Wire format of the Ace of Spades 0.75/0.76 protocol.
//!
//! Everything is little-endian; floats are their IEEE-754 bit pattern. Strings
//! are CP437 unless they start with `0xFF`, in which case they are UTF-8. This
//! mirrors `NetPacketWriter`/`NetPacketReader` in `NetClient.cpp`.

use osp_core::cp437;
use osp_core::error::{CoreError, CoreResult};
use osp_core::math::{IntVector3, Vector3};

/// UTF-8 marker used by OpenSpades when a string cannot be represented in
/// CP437 (`UtfSign` in the C++ code).
pub const UTF8_MARKER: u8 = 0xff;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum PacketType {
    PositionData = 0,
    OrientationData = 1,
    WorldUpdate = 2,
    InputData = 3,
    WeaponInput = 4,
    /// Client→server. The server uses the same value for `SetHp`.
    HitPacket = 5,
    GrenadePacket = 6,
    SetTool = 7,
    SetColour = 8,
    ExistingPlayer = 9,
    ShortPlayerData = 10,
    MoveObject = 11,
    CreatePlayer = 12,
    BlockAction = 13,
    BlockLine = 14,
    StateData = 15,
    KillAction = 16,
    ChatMessage = 17,
    MapStart = 18,
    MapChunk = 19,
    PlayerLeft = 20,
    TerritoryCapture = 21,
    ProgressBar = 22,
    IntelCapture = 23,
    IntelPickup = 24,
    IntelDrop = 25,
    Restock = 26,
    FogColour = 27,
    WeaponReload = 28,
    ChangeTeam = 29,
    ChangeWeapon = 30,
    /// Server→client. The server uses the same value for `HandShakeInit`.
    MapCached = 31,
    HandShakeReturn = 32,
    VersionGet = 33,
    VersionSend = 34,
    ExtensionInfo = 60,
}

impl PacketType {
    /// Server→client alias of [`PacketType::HitPacket`].
    pub const SET_HP: u8 = 5;
    /// Server→client alias of [`PacketType::MapCached`].
    pub const HANDSHAKE_INIT: u8 = 31;

    pub fn from_byte(byte: u8) -> Option<Self> {
        Some(match byte {
            0 => Self::PositionData,
            1 => Self::OrientationData,
            2 => Self::WorldUpdate,
            3 => Self::InputData,
            4 => Self::WeaponInput,
            5 => Self::HitPacket,
            6 => Self::GrenadePacket,
            7 => Self::SetTool,
            8 => Self::SetColour,
            9 => Self::ExistingPlayer,
            10 => Self::ShortPlayerData,
            11 => Self::MoveObject,
            12 => Self::CreatePlayer,
            13 => Self::BlockAction,
            14 => Self::BlockLine,
            15 => Self::StateData,
            16 => Self::KillAction,
            17 => Self::ChatMessage,
            18 => Self::MapStart,
            19 => Self::MapChunk,
            20 => Self::PlayerLeft,
            21 => Self::TerritoryCapture,
            22 => Self::ProgressBar,
            23 => Self::IntelCapture,
            24 => Self::IntelPickup,
            25 => Self::IntelDrop,
            26 => Self::Restock,
            27 => Self::FogColour,
            28 => Self::WeaponReload,
            29 => Self::ChangeTeam,
            30 => Self::ChangeWeapon,
            31 => Self::MapCached,
            32 => Self::HandShakeReturn,
            33 => Self::VersionGet,
            34 => Self::VersionSend,
            60 => Self::ExtensionInfo,
            _ => return None,
        })
    }
}

/// Encodes a UTF-8 string using the original's CP437/UTF-8 marker rules.
pub fn encode_string(text: &str) -> Vec<u8> {
    let encoded = cp437::encode(text, UTF8_MARKER);
    if encoded.contains(&UTF8_MARKER) {
        let mut out = Vec::with_capacity(text.len() + 1);
        out.push(UTF8_MARKER);
        out.extend_from_slice(text.as_bytes());
        out
    } else {
        encoded
    }
}

/// Decodes a CP437 string, honoring the UTF-8 marker.
pub fn decode_string(bytes: &[u8]) -> String {
    if bytes.first() == Some(&UTF8_MARKER) {
        String::from_utf8_lossy(&bytes[1..]).into_owned()
    } else {
        cp437::decode(bytes)
    }
}

/// Packet builder. The first byte is always the packet type.
#[derive(Debug, Clone)]
pub struct PacketWriter {
    data: Vec<u8>,
}

impl PacketWriter {
    pub fn new(packet_type: PacketType) -> Self {
        Self {
            data: vec![packet_type as u8],
        }
    }

    pub fn u8(&mut self, value: u8) -> &mut Self {
        self.data.push(value);
        self
    }

    pub fn u16(&mut self, value: u16) -> &mut Self {
        self.data.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub fn u32(&mut self, value: u32) -> &mut Self {
        self.data.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub fn i32(&mut self, value: i32) -> &mut Self {
        self.data.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub fn f32(&mut self, value: f32) -> &mut Self {
        self.u32(value.to_bits())
    }

    pub fn vector3(&mut self, value: Vector3) -> &mut Self {
        self.f32(value.x).f32(value.y).f32(value.z)
    }

    pub fn int_vector3(&mut self, value: IntVector3) -> &mut Self {
        self.i32(value.x).i32(value.y).i32(value.z)
    }

    /// `WriteColor` order: Z, Y, X, each as a byte.
    pub fn color(&mut self, value: IntVector3) -> &mut Self {
        self.u8(value.z as u8)
            .u8(value.y as u8)
            .u8(value.x as u8)
    }

    pub fn string(&mut self, text: &str) -> &mut Self {
        self.data.extend_from_slice(&encode_string(text));
        self
    }

    /// Writes a string truncated/padded to exactly `len` bytes (names).
    pub fn fixed_string(&mut self, text: &str, len: usize) -> &mut Self {
        let encoded = encode_string(text);
        let take = encoded.len().min(len);
        self.data.extend_from_slice(&encoded[..take]);
        self.data.resize(self.data.len() + (len - take), 0);
        self
    }

    pub fn bytes(&mut self, data: &[u8]) -> &mut Self {
        self.data.extend_from_slice(data);
        self
    }

    pub fn position(&self) -> usize {
        self.data.len()
    }

    pub fn update_u8(&mut self, position: usize, value: u8) -> CoreResult<()> {
        *self
            .data
            .get_mut(position)
            .ok_or_else(|| CoreError::new("RuntimeError", "Invalid write"))? = value;
        Ok(())
    }

    pub fn update_u32(&mut self, position: usize, value: u32) -> CoreResult<()> {
        let end = position + 4;
        self.data
            .get_mut(position..end)
            .ok_or_else(|| CoreError::new("RuntimeError", "Invalid write"))?
            .copy_from_slice(&value.to_le_bytes());
        Ok(())
    }

    pub fn finish(&self) -> Vec<u8> {
        self.data.clone()
    }

    pub fn into_inner(self) -> Vec<u8> {
        self.data
    }
}

/// Packet parser. The type byte is consumed by `new`.
#[derive(Debug, Clone)]
pub struct PacketReader<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> PacketReader<'a> {
    pub fn new(data: &'a [u8]) -> CoreResult<Self> {
        if data.is_empty() {
            return Err(CoreError::new(
                "RuntimeError",
                "Received packet truncated",
            ));
        }
        Ok(Self { data, position: 1 })
    }

    pub fn packet_type(&self) -> Option<PacketType> {
        PacketType::from_byte(self.data[0])
    }

    pub fn type_byte(&self) -> u8 {
        self.data[0]
    }

    pub fn u8(&mut self) -> CoreResult<u8> {
        let value = *self
            .data
            .get(self.position)
            .ok_or_else(truncated)?;
        self.position += 1;
        Ok(value)
    }

    pub fn u16(&mut self) -> CoreResult<u16> {
        let bytes = self.take(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    pub fn u32(&mut self) -> CoreResult<u32> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    pub fn i32(&mut self) -> CoreResult<i32> {
        Ok(self.u32()? as i32)
    }

    pub fn f32(&mut self) -> CoreResult<f32> {
        Ok(f32::from_bits(self.u32()?))
    }

    pub fn vector3(&mut self) -> CoreResult<Vector3> {
        Ok(Vector3::make(self.f32()?, self.f32()?, self.f32()?))
    }

    pub fn int_vector3(&mut self) -> CoreResult<IntVector3> {
        Ok(IntVector3::make(self.i32()?, self.i32()?, self.i32()?))
    }

    /// `ReadIntColor`: Z, Y, X.
    pub fn color(&mut self) -> CoreResult<IntVector3> {
        let z = self.u8()? as i32;
        let y = self.u8()? as i32;
        let x = self.u8()? as i32;
        Ok(IntVector3::make(x, y, z))
    }

    pub fn float_color(&mut self) -> CoreResult<Vector3> {
        let z = self.u8()? as f32 / 255.0;
        let y = self.u8()? as f32 / 255.0;
        let x = self.u8()? as f32 / 255.0;
        Ok(Vector3::make(x, y, z))
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.position)
    }

    pub fn take(&mut self, size: usize) -> CoreResult<&'a [u8]> {
        let end = self.position + size;
        let bytes = self
            .data
            .get(self.position..end)
            .ok_or_else(truncated)?;
        self.position = end;
        Ok(bytes)
    }

    /// Fixed-size string: NUL-terminated within the window, like `ReadString`.
    pub fn fixed_string(&mut self, size: usize) -> CoreResult<String> {
        let bytes = self.take(size)?;
        let nul = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        Ok(decode_string(&bytes[..nul]))
    }

    pub fn remaining_string(&mut self) -> String {
        let bytes = &self.data[self.position..];
        self.position = self.data.len();
        let nul = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        decode_string(&bytes[..nul])
    }
}

fn truncated() -> CoreError {
    CoreError::new("RuntimeError", "Received packet truncated")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn little_endian_and_float_bits() {
        let mut w = PacketWriter::new(PacketType::PositionData);
        w.vector3(Vector3::make(1.0, -2.5, 3.25));
        let bytes = w.finish();
        assert_eq!(bytes[0], 0);
        assert_eq!(&bytes[1..5], &1.0f32.to_le_bytes());
        let mut r = PacketReader::new(&bytes).unwrap();
        assert_eq!(r.packet_type(), Some(PacketType::PositionData));
        assert_eq!(
            r.vector3().unwrap(),
            Vector3::make(1.0, -2.5, 3.25)
        );
    }

    #[test]
    fn color_order_is_z_y_x() {
        let mut w = PacketWriter::new(PacketType::SetColour);
        w.color(IntVector3::make(1, 2, 3));
        assert_eq!(w.finish(), vec![8, 3, 2, 1]);
        let bytes = [8u8, 3, 2, 1];
        let mut r = PacketReader::new(&bytes).unwrap();
        assert_eq!(r.color().unwrap(), IntVector3::make(1, 2, 3));
    }

    #[test]
    fn strings_use_cp437_or_utf8_marker() {
        let mut w = PacketWriter::new(PacketType::ChatMessage);
        w.string("hola ±");
        let bytes = w.finish();
        assert_eq!(bytes[0], 17);
        assert_eq!(decode_string(&bytes[1..]), "hola ±");

        let mut w = PacketWriter::new(PacketType::ChatMessage);
        w.string("hola 😀");
        let bytes = w.finish();
        assert_eq!(bytes[1], UTF8_MARKER);
        assert_eq!(decode_string(&bytes[1..]), "hola 😀");
    }

    #[test]
    fn fixed_string_pads_with_nul() {
        let mut w = PacketWriter::new(PacketType::ExistingPlayer);
        w.fixed_string("abc", 6);
        assert_eq!(w.finish(), b"\x09abc\x00\x00\x00");
        let bytes = b"\x09abc\x00\x00\x00";
        let mut r = PacketReader::new(bytes).unwrap();
        assert_eq!(r.fixed_string(6).unwrap(), "abc");
    }

    #[test]
    fn truncated_packets_error() {
        assert!(PacketReader::new(&[]).is_err());
        let mut r = PacketReader::new(&[0u8, 1]).unwrap();
        assert!(r.u32().is_err());
    }
}
