//! Ace of Spades 0.75/0.76 network protocol.
//!
//! This crate starts with the packet codec used by `NetClient`: the exact
//! little-endian layout and CP437/UTF-8 string rules of the original. The ENet
//! transport and the server→client dispatcher are ported on top of it.

#![forbid(unsafe_code)]

pub mod apply;
pub mod client;
pub mod coords;
pub mod encode;
pub mod net_client;
pub mod protocol;
pub mod server;

pub use apply::WorldSync;
pub use encode::encode as encode_server_packet;
pub use net_client::{NetClient, NetClientStatus, NetEvent};
pub use protocol::{PacketReader, PacketType, PacketWriter, decode_string, encode_string};
pub use server::{ServerPacket, decode as decode_server_packet};
