//! Pure-Rust ENet-compatible transport.
//!
//! Ace of Spades servers speak ENet. The original client links the C ENet
//! library (`Sources/ENet`); this crate replaces it with a Rust implementation
//! of the protocol. `protocol` contains the wire structures and command codec,
//! `range` the adaptive order-2 PPM range coder used for compressed datagrams,
//! `client` a transport-independent client state machine, and `server` the
//! mirror-image server transport (handshake, per-peer reliable channels,
//! acknowledgements, retransmission, fragmentation and disconnection).

#![forbid(unsafe_code)]

pub mod client;
pub mod protocol;
pub mod range;
pub mod server;

pub use client::{ClientState, EnetClient, Event};
pub use protocol::{Command, CommandHeader, Datagram, DatagramCommand, ProtocolHeader};
pub use range::RangeCoder;
pub use server::{EnetServer, PeerState, ServerEvent};
