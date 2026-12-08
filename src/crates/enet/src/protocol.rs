//! ENet wire structures (`Sources/ENet/include/enet/protocol.h`).
//!
//! All multi-byte fields are in network byte order (big-endian), like
//! `ENET_HOST_TO_NET_*` in the C library; single bytes are unchanged. The
//! protocol header's `peer_id` carries flags and the session ID in its high
//! bits; the command header carries the command number plus
//! acknowledge/unsequenced flags.

use osp_core::error::{CoreError, CoreResult};

pub const MINIMUM_MTU: u32 = 576;
pub const MAXIMUM_MTU: u32 = 4096;
pub const MAXIMUM_PACKET_COMMANDS: usize = 32;
pub const MINIMUM_WINDOW_SIZE: u32 = 4096;
pub const MAXIMUM_WINDOW_SIZE: u32 = 65536;
pub const MAXIMUM_PEER_ID: u16 = 0x0fff;

pub const HEADER_FLAG_COMPRESSED: u16 = 1 << 14;
pub const HEADER_FLAG_SENT_TIME: u16 = 1 << 15;
pub const HEADER_FLAG_MASK: u16 = HEADER_FLAG_COMPRESSED | HEADER_FLAG_SENT_TIME;
pub const HEADER_SESSION_MASK: u16 = 3 << 12;
pub const HEADER_SESSION_SHIFT: u16 = 12;

pub const COMMAND_FLAG_ACKNOWLEDGE: u8 = 1 << 7;
pub const COMMAND_FLAG_UNSEQUENCED: u8 = 1 << 6;
pub const COMMAND_MASK: u8 = 0x0f;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum CommandNumber {
    None = 0,
    Acknowledge = 1,
    Connect = 2,
    VerifyConnect = 3,
    Disconnect = 4,
    Ping = 5,
    SendReliable = 6,
    SendUnreliable = 7,
    SendFragment = 8,
    SendUnsequenced = 9,
    BandwidthLimit = 10,
    ThrottleConfigure = 11,
    SendUnreliableFragment = 12,
}

impl CommandNumber {
    pub fn from_byte(byte: u8) -> Option<Self> {
        Some(match byte & COMMAND_MASK {
            0 => Self::None,
            1 => Self::Acknowledge,
            2 => Self::Connect,
            3 => Self::VerifyConnect,
            4 => Self::Disconnect,
            5 => Self::Ping,
            6 => Self::SendReliable,
            7 => Self::SendUnreliable,
            8 => Self::SendFragment,
            9 => Self::SendUnsequenced,
            10 => Self::BandwidthLimit,
            11 => Self::ThrottleConfigure,
            12 => Self::SendUnreliableFragment,
            _ => return None,
        })
    }
}

/// A decoded ENet datagram header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProtocolHeader {
    pub peer_id: u16,
    pub session_id: u16,
    pub sent_time: Option<u16>,
    pub compressed: bool,
}

impl ProtocolHeader {
    /// Parses the header and returns it with the number of bytes consumed.
    pub fn parse(data: &[u8]) -> CoreResult<(Self, usize)> {
        if data.len() < 2 {
            return Err(truncated());
        }
        let raw = u16::from_be_bytes([data[0], data[1]]);
        let compressed = raw & HEADER_FLAG_COMPRESSED != 0;
        let has_time = raw & HEADER_FLAG_SENT_TIME != 0;
        let session_id = (raw & HEADER_SESSION_MASK) >> HEADER_SESSION_SHIFT;
        let peer_id = raw & !(HEADER_FLAG_MASK | HEADER_SESSION_MASK);
        let header_size = if has_time { 4 } else { 2 };
        if data.len() < header_size {
            return Err(truncated());
        }
        let sent_time = if has_time {
            Some(u16::from_be_bytes([data[2], data[3]]))
        } else {
            None
        };
        Ok((
            Self {
                peer_id,
                session_id,
                sent_time,
                compressed,
            },
            header_size,
        ))
    }

    pub fn write(&self, sent_time: u16) -> Vec<u8> {
        let mut raw = self.peer_id
            | ((self.session_id << HEADER_SESSION_SHIFT) & HEADER_SESSION_MASK);
        if self.compressed {
            raw |= HEADER_FLAG_COMPRESSED;
        }
        raw |= HEADER_FLAG_SENT_TIME;
        let mut out = raw.to_be_bytes().to_vec();
        out.extend_from_slice(&sent_time.to_be_bytes());
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandHeader {
    /// Command number plus `COMMAND_FLAG_*` bits.
    pub command: u8,
    pub channel_id: u8,
    pub reliable_sequence_number: u16,
}

impl CommandHeader {
    pub fn number(&self) -> Option<CommandNumber> {
        CommandNumber::from_byte(self.command)
    }

    pub fn acknowledges(&self) -> bool {
        self.command & COMMAND_FLAG_ACKNOWLEDGE != 0
    }

    fn parse(data: &[u8]) -> CoreResult<Self> {
        if data.len() < 4 {
            return Err(truncated());
        }
        Ok(Self {
            command: data[0],
            channel_id: data[1],
            reliable_sequence_number: u16::from_be_bytes([data[2], data[3]]),
        })
    }

    fn write(&self) -> [u8; 4] {
        let seq = self.reliable_sequence_number.to_be_bytes();
        [self.command, self.channel_id, seq[0], seq[1]]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Connect {
    pub outgoing_peer_id: u16,
    pub incoming_session_id: u8,
    pub outgoing_session_id: u8,
    pub mtu: u32,
    pub window_size: u32,
    pub channel_count: u32,
    pub incoming_bandwidth: u32,
    pub outgoing_bandwidth: u32,
    pub packet_throttle_interval: u32,
    pub packet_throttle_acceleration: u32,
    pub packet_throttle_deceleration: u32,
    pub connect_id: u32,
    pub data: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerifyConnect {
    pub outgoing_peer_id: u16,
    pub incoming_session_id: u8,
    pub outgoing_session_id: u8,
    pub mtu: u32,
    pub window_size: u32,
    pub channel_count: u32,
    pub incoming_bandwidth: u32,
    pub outgoing_bandwidth: u32,
    pub packet_throttle_interval: u32,
    pub packet_throttle_acceleration: u32,
    pub packet_throttle_deceleration: u32,
    pub connect_id: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Acknowledge {
        header: CommandHeader,
        received_reliable_sequence_number: u16,
        received_sent_time: u16,
    },
    Connect {
        header: CommandHeader,
        connect: Connect,
    },
    VerifyConnect {
        header: CommandHeader,
        verify: VerifyConnect,
    },
    Disconnect {
        header: CommandHeader,
        data: u32,
    },
    Ping {
        header: CommandHeader,
    },
    SendReliable {
        header: CommandHeader,
        data_length: u16,
    },
    SendUnreliable {
        header: CommandHeader,
        unreliable_sequence_number: u16,
        data_length: u16,
    },
    SendUnsequenced {
        header: CommandHeader,
        unsequenced_group: u16,
        data_length: u16,
    },
    SendFragment {
        header: CommandHeader,
        start_sequence_number: u16,
        data_length: u16,
        fragment_count: u32,
        fragment_number: u32,
        total_length: u32,
        fragment_offset: u32,
    },
    BandwidthLimit {
        header: CommandHeader,
        incoming_bandwidth: u32,
        outgoing_bandwidth: u32,
    },
    ThrottleConfigure {
        header: CommandHeader,
        packet_throttle_interval: u32,
        packet_throttle_acceleration: u32,
        packet_throttle_deceleration: u32,
    },
}

impl Command {
    pub fn header(&self) -> CommandHeader {
        match self {
            Self::Acknowledge { header, .. }
            | Self::Connect { header, .. }
            | Self::VerifyConnect { header, .. }
            | Self::Disconnect { header, .. }
            | Self::Ping { header }
            | Self::SendReliable { header, .. }
            | Self::SendUnreliable { header, .. }
            | Self::SendUnsequenced { header, .. }
            | Self::SendFragment { header, .. }
            | Self::BandwidthLimit { header, .. }
            | Self::ThrottleConfigure { header, .. } => *header,
        }
    }

    /// Parses one command (including its header). `size` is the header plus
    /// the command-specific body; the payload of `SendReliable` follows it.
    pub fn parse(data: &[u8]) -> CoreResult<(Self, usize)> {
        let header = CommandHeader::parse(data)?;
        let number = header.number().ok_or_else(|| {
            CoreError::new(
                "RuntimeError",
                format!("Invalid ENet command number: {}", header.command),
            )
        })?;
        let body = &data[4..];
        let command = match number {
            CommandNumber::Acknowledge => {
                need(body, 4)?;
                Self::Acknowledge {
                    header,
                    received_reliable_sequence_number: u16::from_be_bytes([body[0], body[1]]),
                    received_sent_time: u16::from_be_bytes([body[2], body[3]]),
                }
            }
            CommandNumber::Connect => {
                need(body, 44)?;
                Self::Connect {
                    header,
                    connect: read_connect(&body[..44]),
                }
            }
            CommandNumber::VerifyConnect => {
                need(body, 40)?;
                Self::VerifyConnect {
                    header,
                    verify: read_verify(&body[..40]),
                }
            }
            CommandNumber::Disconnect => {
                need(body, 4)?;
                Self::Disconnect {
                    header,
                    data: u32::from_be_bytes([body[0], body[1], body[2], body[3]]),
                }
            }
            CommandNumber::Ping => Self::Ping { header },
            CommandNumber::SendReliable => {
                need(body, 2)?;
                Self::SendReliable {
                    header,
                    data_length: u16::from_be_bytes([body[0], body[1]]),
                }
            }
            CommandNumber::SendUnreliable => {
                need(body, 4)?;
                Self::SendUnreliable {
                    header,
                    unreliable_sequence_number: u16::from_be_bytes([body[0], body[1]]),
                    data_length: u16::from_be_bytes([body[2], body[3]]),
                }
            }
            CommandNumber::SendUnsequenced => {
                need(body, 4)?;
                Self::SendUnsequenced {
                    header,
                    unsequenced_group: u16::from_be_bytes([body[0], body[1]]),
                    data_length: u16::from_be_bytes([body[2], body[3]]),
                }
            }
            CommandNumber::SendFragment | CommandNumber::SendUnreliableFragment => {
                need(body, 20)?;
                Self::SendFragment {
                    header,
                    start_sequence_number: u16::from_be_bytes([body[0], body[1]]),
                    data_length: u16::from_be_bytes([body[2], body[3]]),
                    fragment_count: u32::from_be_bytes([body[4], body[5], body[6], body[7]]),
                    fragment_number: u32::from_be_bytes([body[8], body[9], body[10], body[11]]),
                    total_length: u32::from_be_bytes([body[12], body[13], body[14], body[15]]),
                    fragment_offset: u32::from_be_bytes([body[16], body[17], body[18], body[19]]),
                }
            }
            CommandNumber::BandwidthLimit => {
                need(body, 8)?;
                Self::BandwidthLimit {
                    header,
                    incoming_bandwidth: u32::from_be_bytes([body[0], body[1], body[2], body[3]]),
                    outgoing_bandwidth: u32::from_be_bytes([body[4], body[5], body[6], body[7]]),
                }
            }
            CommandNumber::ThrottleConfigure => {
                need(body, 12)?;
                Self::ThrottleConfigure {
                    header,
                    packet_throttle_interval: u32::from_be_bytes([
                        body[0], body[1], body[2], body[3],
                    ]),
                    packet_throttle_acceleration: u32::from_be_bytes([
                        body[4], body[5], body[6], body[7],
                    ]),
                    packet_throttle_deceleration: u32::from_be_bytes([
                        body[8], body[9], body[10], body[11],
                    ]),
                }
            }
            CommandNumber::None => {
                return Err(CoreError::new("RuntimeError", "Unexpected NONE command"));
            }
        };
        let size = 4 + command_body_size(&command);
        Ok((command, size))
    }

    pub fn write(&self) -> Vec<u8> {
        let mut out = self.header().write().to_vec();
        match self {
            Self::Acknowledge {
                received_reliable_sequence_number,
                received_sent_time,
                ..
            } => {
                out.extend_from_slice(&received_reliable_sequence_number.to_be_bytes());
                out.extend_from_slice(&received_sent_time.to_be_bytes());
            }
            Self::Connect { connect, .. } => write_connect(&mut out, connect),
            Self::VerifyConnect { verify, .. } => write_verify(&mut out, verify),
            Self::Disconnect { data, .. } => out.extend_from_slice(&data.to_be_bytes()),
            Self::Ping { .. } => {}
            Self::SendReliable { data_length, .. } => {
                out.extend_from_slice(&data_length.to_be_bytes())
            }
            Self::SendUnreliable {
                unreliable_sequence_number,
                data_length,
                ..
            } => {
                out.extend_from_slice(&unreliable_sequence_number.to_be_bytes());
                out.extend_from_slice(&data_length.to_be_bytes());
            }
            Self::SendUnsequenced {
                unsequenced_group,
                data_length,
                ..
            } => {
                out.extend_from_slice(&unsequenced_group.to_be_bytes());
                out.extend_from_slice(&data_length.to_be_bytes());
            }
            Self::SendFragment {
                start_sequence_number,
                data_length,
                fragment_count,
                fragment_number,
                total_length,
                fragment_offset,
                ..
            } => {
                out.extend_from_slice(&start_sequence_number.to_be_bytes());
                out.extend_from_slice(&data_length.to_be_bytes());
                out.extend_from_slice(&fragment_count.to_be_bytes());
                out.extend_from_slice(&fragment_number.to_be_bytes());
                out.extend_from_slice(&total_length.to_be_bytes());
                out.extend_from_slice(&fragment_offset.to_be_bytes());
            }
            Self::BandwidthLimit {
                incoming_bandwidth,
                outgoing_bandwidth,
                ..
            } => {
                out.extend_from_slice(&incoming_bandwidth.to_be_bytes());
                out.extend_from_slice(&outgoing_bandwidth.to_be_bytes());
            }
            Self::ThrottleConfigure {
                packet_throttle_interval,
                packet_throttle_acceleration,
                packet_throttle_deceleration,
                ..
            } => {
                out.extend_from_slice(&packet_throttle_interval.to_be_bytes());
                out.extend_from_slice(&packet_throttle_acceleration.to_be_bytes());
                out.extend_from_slice(&packet_throttle_deceleration.to_be_bytes());
            }
        }
        out
    }
}

fn command_body_size(command: &Command) -> usize {
    match command {
        Command::Acknowledge { .. } => 4,
        Command::Connect { .. } => 44,
        Command::VerifyConnect { .. } => 40,
        Command::Disconnect { .. } => 4,
        Command::Ping { .. } => 0,
        Command::SendReliable { .. } => 2,
        Command::SendUnreliable { .. } => 4,
        Command::SendUnsequenced { .. } => 4,
        Command::SendFragment { .. } => 20,
        Command::BandwidthLimit { .. } => 8,
        Command::ThrottleConfigure { .. } => 12,
    }
}

fn read_connect(b: &[u8]) -> Connect {
    Connect {
        outgoing_peer_id: u16::from_be_bytes([b[0], b[1]]),
        incoming_session_id: b[2],
        outgoing_session_id: b[3],
        mtu: u32::from_be_bytes([b[4], b[5], b[6], b[7]]),
        window_size: u32::from_be_bytes([b[8], b[9], b[10], b[11]]),
        channel_count: u32::from_be_bytes([b[12], b[13], b[14], b[15]]),
        incoming_bandwidth: u32::from_be_bytes([b[16], b[17], b[18], b[19]]),
        outgoing_bandwidth: u32::from_be_bytes([b[20], b[21], b[22], b[23]]),
        packet_throttle_interval: u32::from_be_bytes([b[24], b[25], b[26], b[27]]),
        packet_throttle_acceleration: u32::from_be_bytes([b[28], b[29], b[30], b[31]]),
        packet_throttle_deceleration: u32::from_be_bytes([b[32], b[33], b[34], b[35]]),
        connect_id: u32::from_be_bytes([b[36], b[37], b[38], b[39]]),
        data: u32::from_be_bytes([b[40], b[41], b[42], b[43]]),
    }
}

fn write_connect(out: &mut Vec<u8>, c: &Connect) {
    out.extend_from_slice(&c.outgoing_peer_id.to_be_bytes());
    out.push(c.incoming_session_id);
    out.push(c.outgoing_session_id);
    for value in [
        c.mtu,
        c.window_size,
        c.channel_count,
        c.incoming_bandwidth,
        c.outgoing_bandwidth,
        c.packet_throttle_interval,
        c.packet_throttle_acceleration,
        c.packet_throttle_deceleration,
        c.connect_id,
        c.data,
    ] {
        out.extend_from_slice(&value.to_be_bytes());
    }
}

fn read_verify(b: &[u8]) -> VerifyConnect {
    VerifyConnect {
        outgoing_peer_id: u16::from_be_bytes([b[0], b[1]]),
        incoming_session_id: b[2],
        outgoing_session_id: b[3],
        mtu: u32::from_be_bytes([b[4], b[5], b[6], b[7]]),
        window_size: u32::from_be_bytes([b[8], b[9], b[10], b[11]]),
        channel_count: u32::from_be_bytes([b[12], b[13], b[14], b[15]]),
        incoming_bandwidth: u32::from_be_bytes([b[16], b[17], b[18], b[19]]),
        outgoing_bandwidth: u32::from_be_bytes([b[20], b[21], b[22], b[23]]),
        packet_throttle_interval: u32::from_be_bytes([b[24], b[25], b[26], b[27]]),
        packet_throttle_acceleration: u32::from_be_bytes([b[28], b[29], b[30], b[31]]),
        packet_throttle_deceleration: u32::from_be_bytes([b[32], b[33], b[34], b[35]]),
        connect_id: u32::from_be_bytes([b[36], b[37], b[38], b[39]]),
    }
}

fn write_verify(out: &mut Vec<u8>, c: &VerifyConnect) {
    out.extend_from_slice(&c.outgoing_peer_id.to_be_bytes());
    out.push(c.incoming_session_id);
    out.push(c.outgoing_session_id);
    for value in [
        c.mtu,
        c.window_size,
        c.channel_count,
        c.incoming_bandwidth,
        c.outgoing_bandwidth,
        c.packet_throttle_interval,
        c.packet_throttle_acceleration,
        c.packet_throttle_deceleration,
        c.connect_id,
    ] {
        out.extend_from_slice(&value.to_be_bytes());
    }
}

fn need(data: &[u8], size: usize) -> CoreResult<()> {
    if data.len() < size {
        Err(truncated())
    } else {
        Ok(())
    }
}

fn truncated() -> CoreError {
    CoreError::new("RuntimeError", "ENet packet truncated")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(command: u8) -> CommandHeader {
        CommandHeader {
            command,
            channel_id: 0,
            reliable_sequence_number: 7,
        }
    }

    #[test]
    fn header_flags_and_session() {
        let header = ProtocolHeader {
            peer_id: 0x123,
            session_id: 2,
            sent_time: Some(99),
            compressed: true,
        };
        let bytes = header.write(1234);
        let (parsed, size) = ProtocolHeader::parse(&bytes).unwrap();
        assert_eq!(size, 4);
        assert_eq!(parsed.peer_id, 0x123);
        assert_eq!(parsed.session_id, 2);
        assert_eq!(parsed.sent_time, Some(1234));
        assert!(parsed.compressed);
    }

    #[test]
    fn connect_datagram_uses_network_byte_order() {
        // Byte layout captured from a stock libenet (`pyenet`) client, which
        // is what piqueserver speaks. This pins the big-endian encoding that a
        // little-endian implementation would silently get wrong.
        let connect = Connect {
            outgoing_peer_id: 0x0000,
            incoming_session_id: 0xff,
            outgoing_session_id: 0xff,
            mtu: 1400,
            window_size: 65536,
            channel_count: 1,
            incoming_bandwidth: 0,
            outgoing_bandwidth: 0,
            packet_throttle_interval: 5000,
            packet_throttle_acceleration: 2,
            packet_throttle_deceleration: 2,
            connect_id: 0x2b6f_9b8d,
            data: 3,
        };
        let datagram = Datagram {
            header: ProtocolHeader {
                peer_id: MAXIMUM_PEER_ID,
                session_id: 0,
                sent_time: Some(0),
                compressed: false,
            },
            commands: vec![DatagramCommand {
                command: Command::Connect {
                    header: CommandHeader {
                        command: CommandNumber::Connect as u8 | COMMAND_FLAG_ACKNOWLEDGE,
                        channel_id: 0xff,
                        reliable_sequence_number: 1,
                    },
                    connect,
                },
                payload: Vec::new(),
            }],
        };
        let wire = datagram.write(0);
        assert_eq!(wire.len(), 52);
        assert_eq!(&wire[0..2], &[0x8f, 0xff]); // peerID | SENT_TIME
        assert_eq!(&wire[2..4], &[0x00, 0x00]); // sentTime
        assert_eq!(&wire[4..8], &[0x82, 0xff, 0x00, 0x01]); // CONNECT|ACK, ch 0xFF, seq 1
        assert_eq!(&wire[8..10], &[0x00, 0x00]); // outgoingPeerID
        assert_eq!(&wire[10..12], &[0xff, 0xff]); // sessions
        assert_eq!(&wire[12..16], &[0x00, 0x00, 0x05, 0x78]); // mtu 1400
        assert_eq!(&wire[16..20], &[0x00, 0x01, 0x00, 0x00]); // window 65536
        assert_eq!(&wire[20..24], &[0x00, 0x00, 0x00, 0x01]); // channels
        assert_eq!(&wire[32..36], &[0x00, 0x00, 0x13, 0x88]); // throttle 5000
        assert_eq!(&wire[44..48], &[0x2b, 0x6f, 0x9b, 0x8d]); // connectID
        assert_eq!(&wire[48..52], &[0x00, 0x00, 0x00, 0x03]); // data 3

        let parsed = Datagram::parse(&wire).unwrap();
        match &parsed.commands[0].command {
            Command::Connect { connect, .. } => {
                assert_eq!(connect.mtu, 1400);
                assert_eq!(connect.window_size, 65536);
                assert_eq!(connect.channel_count, 1);
                assert_eq!(connect.packet_throttle_interval, 5000);
                assert_eq!(connect.connect_id, 0x2b6f_9b8d);
                assert_eq!(connect.data, 3);
            }
            other => panic!("expected CONNECT, got {other:?}"),
        }
    }

    #[test]
    fn connect_roundtrip() {
        let connect = Connect {
            outgoing_peer_id: 0xffff,
            incoming_session_id: 1,
            outgoing_session_id: 2,
            mtu: 1400,
            window_size: 65536,
            channel_count: 1,
            incoming_bandwidth: 0,
            outgoing_bandwidth: 0,
            packet_throttle_interval: 5000,
            packet_throttle_acceleration: 2,
            packet_throttle_deceleration: 2,
            connect_id: 0xdead_beef,
            data: 3,
        };
        let command = Command::Connect {
            header: header(CommandNumber::Connect as u8 | COMMAND_FLAG_ACKNOWLEDGE),
            connect,
        };
        let bytes = command.write();
        let (parsed, size) = Command::parse(&bytes).unwrap();
        assert_eq!(size, bytes.len());
        assert_eq!(parsed, command);
    }

    #[test]
    fn verify_roundtrip() {
        let verify = VerifyConnect {
            outgoing_peer_id: 5,
            incoming_session_id: 2,
            outgoing_session_id: 1,
            mtu: 1400,
            window_size: 65536,
            channel_count: 1,
            incoming_bandwidth: 1000,
            outgoing_bandwidth: 2000,
            packet_throttle_interval: 5000,
            packet_throttle_acceleration: 2,
            packet_throttle_deceleration: 2,
            connect_id: 7,
        };
        let command = Command::VerifyConnect {
            header: header(CommandNumber::VerifyConnect as u8 | COMMAND_FLAG_ACKNOWLEDGE),
            verify,
        };
        let bytes = command.write();
        let (parsed, _) = Command::parse(&bytes).unwrap();
        assert_eq!(parsed, command);
    }

    #[test]
    fn send_reliable_and_fragment() {
        let command = Command::SendReliable {
            header: header(CommandNumber::SendReliable as u8 | COMMAND_FLAG_ACKNOWLEDGE),
            data_length: 42,
        };
        let bytes = command.write();
        assert_eq!(bytes.len(), 6);
        assert_eq!(Command::parse(&bytes).unwrap().0, command);

        let fragment = Command::SendFragment {
            header: header(CommandNumber::SendFragment as u8 | COMMAND_FLAG_ACKNOWLEDGE),
            start_sequence_number: 1,
            data_length: 100,
            fragment_count: 3,
            fragment_number: 2,
            total_length: 300,
            fragment_offset: 200,
        };
        let bytes = fragment.write();
        assert_eq!(bytes.len(), 24);
        assert_eq!(Command::parse(&bytes).unwrap().0, fragment);
    }

    #[test]
    fn datagram_with_payload_roundtrip() {
        let datagram = Datagram {
            header: ProtocolHeader {
                peer_id: 9,
                session_id: 1,
                sent_time: Some(1),
                compressed: false,
            },
            commands: vec![
                DatagramCommand {
                    command: Command::SendReliable {
                        header: header(CommandNumber::SendReliable as u8 | COMMAND_FLAG_ACKNOWLEDGE),
                        data_length: 3,
                    },
                    payload: b"abc".to_vec(),
                },
                DatagramCommand {
                    command: Command::Ping {
                        header: header(CommandNumber::Ping as u8),
                    },
                    payload: Vec::new(),
                },
            ],
        };
        let bytes = datagram.write(77);
        let parsed = Datagram::parse(&bytes).unwrap();
        assert_eq!(parsed.commands.len(), 2);
        assert_eq!(parsed.commands[0].payload, b"abc");
        assert_eq!(parsed.commands[1].payload, Vec::<u8>::new());
        assert_eq!(parsed.header.peer_id, 9);
        assert_eq!(parsed.header.sent_time, Some(77));
    }

    #[test]
    fn compressed_datagrams_are_rejected_for_now() {
        let header = ProtocolHeader {
            peer_id: 0,
            session_id: 0,
            sent_time: Some(0),
            compressed: true,
        };
        assert!(Datagram::parse(&header.write(0)).is_err());
    }

    #[test]
    fn truncated_command_errors() {
        assert!(Command::parse(&[1, 0, 0, 0]).is_err());
        assert!(ProtocolHeader::parse(&[0]).is_err());
    }
}

/// One command and its trailing payload (reliable/unreliable/fragment data).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatagramCommand {
    pub command: Command,
    pub payload: Vec<u8>,
}

/// A complete ENet UDP datagram.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Datagram {
    pub header: ProtocolHeader,
    pub commands: Vec<DatagramCommand>,
}

impl Datagram {
    pub fn parse(data: &[u8]) -> CoreResult<Self> {
        let (header, mut position) = ProtocolHeader::parse(data)?;
        if header.compressed {
            return Err(CoreError::new(
                "RuntimeError",
                "compressed ENet datagrams require the range coder",
            ));
        }

        let mut commands = Vec::new();
        while position < data.len() {
            let (command, size) = Command::parse(&data[position..])?;
            let payload_len = match &command {
                Command::SendReliable { data_length, .. }
                | Command::SendUnreliable { data_length, .. }
                | Command::SendUnsequenced { data_length, .. }
                | Command::SendFragment { data_length, .. } => *data_length as usize,
                _ => 0,
            };
            let end = position + size + payload_len;
            if end > data.len() {
                return Err(CoreError::new(
                    "RuntimeError",
                    "ENet packet truncated in command payload",
                ));
            }
            let payload = data[position + size..end].to_vec();
            commands.push(DatagramCommand { command, payload });
            position = end;
        }
        Ok(Self { header, commands })
    }

    pub fn write(&self, sent_time: u16) -> Vec<u8> {
        let mut out = self.header.write(sent_time);
        for item in &self.commands {
            out.extend_from_slice(&item.command.write());
            out.extend_from_slice(&item.payload);
        }
        out
    }
}
