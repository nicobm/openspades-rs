//! Pure-Rust ENet-compatible transport.
//!
//! Ace of Spades servers speak ENet. The original client links the C ENet
//! library (`Sources/ENet`); this crate replaces it with a Rust implementation
//! of the protocol. `protocol` contains the wire structures and command codec,
//! the adaptive range coder and the connection state machine are built on top
//! of it next.

pub mod protocol;
pub mod range;

pub use protocol::{Command, CommandHeader, Datagram, DatagramCommand, ProtocolHeader};
pub use range::RangeCoder;
