//! Transport-independent ENet client state machine.
//!
//! This module implements the client half of the ENet protocol on top of the
//! wire structures in [`crate::protocol`]:
//!
//! * the CONNECT / VERIFY_CONNECT handshake (peer IDs, session IDs, connect
//!   ID, MTU, window size and channel count),
//! * reliable channels with sequence numbers, acknowledgements, a bounded
//!   32-command window per channel, retransmission and timeouts,
//! * unreliable and unsequenced delivery,
//! * SEND_FRAGMENT fragmentation and reassembly,
//! * PING and DISCONNECT, and
//! * optional range-coder compression of datagram command sections.
//!
//! The type performs no I/O. A caller is expected to move the produced byte
//! buffers over whatever transport it has (UDP in the real client) and feed
//! received datagrams back with a millisecond clock:
//!
//! ```ignore
//! let mut client = EnetClient::new(0, 2, 1400);
//! for datagram in client.connect() {
//!     socket.send(&datagram.write(0));
//! }
//! // ... on every received datagram:
//! let events = client.handle_datagram(&bytes, now_ms);
//! // ... on every tick:
//! for bytes in client.poll_transmit(now_ms) {
//!     socket.send(&bytes);
//! }
//! ```

use std::collections::{BTreeMap, VecDeque};

use osp_core::error::{CoreError, CoreResult};

use crate::protocol::{
    COMMAND_FLAG_ACKNOWLEDGE, Command, CommandHeader, CommandNumber, Connect, Datagram,
    DatagramCommand, HEADER_SESSION_MASK, HEADER_SESSION_SHIFT, MAXIMUM_MTU,
    MAXIMUM_PACKET_COMMANDS, MAXIMUM_PEER_ID, MAXIMUM_WINDOW_SIZE, MINIMUM_MTU,
    MINIMUM_WINDOW_SIZE, ProtocolHeader, VerifyConnect,
};
use crate::range::RangeCoder;

/// Number of unacknowledged reliable commands allowed per channel.
pub const RELIABLE_WINDOW_SIZE: usize = 32;

/// ENet's maximum fragment count (`ENET_PROTOCOL_MAXIMUM_FRAGMENT_COUNT`).
pub const MAXIMUM_FRAGMENT_COUNT: u32 = 1024 * 1024;

/// Upper bound on a reassembled packet, matching ENet's default maximum
/// packet size.
pub const MAXIMUM_PACKET_SIZE: u32 = 32 * 1024 * 1024;

/// Default retransmission timeout, matching `ENET_PEER_DEFAULT_ROUND_TRIP_TIME`.
pub const DEFAULT_RTO_MS: u64 = 500;

/// Default automatic ping interval, matching `ENET_PEER_PING_INTERVAL`.
pub const DEFAULT_PING_INTERVAL_MS: u64 = 500;

/// Default connection timeout (`ENET_PEER_TIMEOUT_MAXIMUM`).
pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;

/// ENet peer states used by the client side of a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientState {
    Disconnected,
    Connecting,
    Connected,
    Disconnecting,
    Zombie,
}

/// Events produced by [`EnetClient::handle_datagram`] and
/// [`EnetClient::drain_events`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Connected,
    Packet { channel: u8, data: Vec<u8> },
    Disconnected,
}

#[derive(Debug, Clone)]
struct Outgoing {
    command: Command,
    payload: Vec<u8>,
    reliable: bool,
}

#[derive(Debug, Clone)]
struct SentReliable {
    channel: u8,
    sequence: u16,
    command: Command,
    payload: Vec<u8>,
    sent_time: u64,
    first_sent_time: u64,
    rto: u64,
    attempts: u32,
    needs_retransmit: bool,
}

#[derive(Debug, Clone)]
struct PendingAck {
    channel: u8,
    sequence: u16,
    sent_time: u16,
}

impl PendingAck {
    fn into_command(self) -> Command {
        Command::Acknowledge {
            header: CommandHeader {
                command: CommandNumber::Acknowledge as u8,
                channel_id: self.channel,
                reliable_sequence_number: self.sequence,
            },
            received_reliable_sequence_number: self.sequence,
            received_sent_time: self.sent_time,
        }
    }
}

#[derive(Debug)]
struct FragmentAssembly {
    fragment_count: u32,
    total_length: u32,
    data: Vec<u8>,
    received: Vec<bool>,
    received_count: u32,
}

#[derive(Debug, Default)]
struct Channel {
    outgoing_reliable_seq: u16,
    outgoing_unreliable_seq: u16,
    incoming_reliable_seq: u16,
    incoming_unreliable_seq: u16,
    outgoing: VecDeque<Outgoing>,
    /// Complete reliable messages waiting for their turn in sequence order.
    pending_reliable: BTreeMap<u16, Vec<u8>>,
    /// Unreliable messages keyed by (reliable baseline, unreliable sequence).
    pending_unreliable: BTreeMap<(u16, u16), Vec<u8>>,
    /// In-progress fragment reassemblies keyed by start sequence number.
    assemblies: BTreeMap<u16, FragmentAssembly>,
    /// Complete fragment reassemblies keyed by start sequence number.
    completed_assemblies: BTreeMap<u16, (u32, Vec<u8>)>,
}

/// A client endpoint speaking ENet to one server.
pub struct EnetClient {
    local_peer_id: u16,
    outgoing_peer_id: u16,
    incoming_session_id: u16,
    outgoing_session_id: u16,
    connect_id: u32,
    /// Value carried by the CONNECT command's `data` field. ENet exposes it to
    /// the server as `peer.eventData`; pyspades/piqueserver stores the protocol
    /// version there (3 for 0.75, 4 for 0.76).
    connect_data: u32,
    mtu: u32,
    window_size: u32,
    state: ClientState,
    channels: Vec<Channel>,
    control_queue: VecDeque<Outgoing>,
    sent_reliable: Vec<SentReliable>,
    acknowledgements: VecDeque<PendingAck>,
    pending_events: Vec<Event>,
    next_control_sequence: u16,
    round_trip_time: u64,
    round_trip_variance: u64,
    last_receive_time: u64,
    ping_interval_ms: u64,
    timeout_ms: u64,
    compression: bool,
    range_coder: RangeCoder,
    round_robin_channel: usize,
}

impl EnetClient {
    /// Creates a client that will advertise `peer` as its peer slot ID.
    ///
    /// `channels` is clamped to ENet's 1..=255 range and `mtu` to
    /// 576..=4096. The connect ID is derived deterministically from these
    /// values; use [`EnetClient::with_connect_id`] to choose one explicitly.
    pub fn new(peer: u16, channels: u32, mtu: u32) -> Self {
        let channel_count = channels.clamp(1, 255) as usize;
        let mtu = mtu.clamp(MINIMUM_MTU, MAXIMUM_MTU);
        let connect_id = 0x9e37_79b9u32 ^ ((peer as u32) << 16) ^ (channel_count as u32) ^ mtu;
        let connect_id = if connect_id == 0 { 1 } else { connect_id };

        Self {
            local_peer_id: peer & MAXIMUM_PEER_ID,
            outgoing_peer_id: MAXIMUM_PEER_ID,
            incoming_session_id: 0xFF,
            outgoing_session_id: 0xFF,
            connect_id,
            connect_data: 0,
            mtu,
            window_size: MAXIMUM_WINDOW_SIZE,
            state: ClientState::Disconnected,
            channels: (0..channel_count).map(|_| Channel::default()).collect(),
            control_queue: VecDeque::new(),
            sent_reliable: Vec::new(),
            acknowledgements: VecDeque::new(),
            pending_events: Vec::new(),
            next_control_sequence: 0,
            round_trip_time: DEFAULT_RTO_MS,
            round_trip_variance: 0,
            last_receive_time: 0,
            ping_interval_ms: DEFAULT_PING_INTERVAL_MS,
            timeout_ms: DEFAULT_TIMEOUT_MS,
            compression: true,
            range_coder: RangeCoder::new(),
            round_robin_channel: 0,
        }
    }

    /// Overrides the connect ID used in the CONNECT command.
    pub fn with_connect_id(mut self, connect_id: u32) -> Self {
        self.connect_id = connect_id;
        self
    }

    /// Sets the CONNECT command's `data` field (ENet's `peer.eventData`).
    pub fn with_connect_data(mut self, connect_data: u32) -> Self {
        self.connect_data = connect_data;
        self
    }

    pub fn connect_data(&self) -> u32 {
        self.connect_data
    }

    /// Enables or disables range-coder compression (enabled by default, like
    /// the OpenSpades client).
    pub fn set_compression(&mut self, enabled: bool) {
        self.compression = enabled;
    }

    /// Sets the automatic ping interval in milliseconds; 0 disables pings.
    pub fn set_ping_interval(&mut self, interval_ms: u64) {
        self.ping_interval_ms = interval_ms;
    }

    /// Sets the connection timeout in milliseconds.
    pub fn set_timeout(&mut self, timeout_ms: u64) {
        self.timeout_ms = timeout_ms;
    }

    pub fn local_peer_id(&self) -> u16 {
        self.local_peer_id
    }

    pub fn outgoing_peer_id(&self) -> u16 {
        self.outgoing_peer_id
    }

    pub fn connect_id(&self) -> u32 {
        self.connect_id
    }

    pub fn mtu(&self) -> u32 {
        self.mtu
    }

    pub fn window_size(&self) -> u32 {
        self.window_size
    }

    pub fn channel_count(&self) -> usize {
        self.channels.len()
    }

    pub fn state(&self) -> ClientState {
        self.state
    }

    pub fn is_connected(&self) -> bool {
        self.state == ClientState::Connected
    }

    /// Starts the handshake and returns the CONNECT datagram to transmit.
    ///
    /// The command is also recorded as in flight, so [`EnetClient::poll_transmit`]
    /// retransmits it if the server does not answer. Calling `connect` while
    /// not disconnected returns an empty vector.
    pub fn connect(&mut self) -> Vec<Datagram> {
        if self.state != ClientState::Disconnected {
            return Vec::new();
        }

        self.reset_session();
        self.state = ClientState::Connecting;

        let connect = Connect {
            outgoing_peer_id: self.local_peer_id,
            incoming_session_id: 0xFF,
            outgoing_session_id: 0xFF,
            mtu: self.mtu,
            window_size: self.window_size,
            channel_count: self.channels.len() as u32,
            incoming_bandwidth: 0,
            outgoing_bandwidth: 0,
            packet_throttle_interval: 5000,
            packet_throttle_acceleration: 2,
            packet_throttle_deceleration: 2,
            connect_id: self.connect_id,
            data: self.connect_data,
        };

        let sequence = self.next_control_sequence();
        let command = Command::Connect {
            header: CommandHeader {
                command: CommandNumber::Connect as u8 | COMMAND_FLAG_ACKNOWLEDGE,
                channel_id: 0xFF,
                reliable_sequence_number: sequence,
            },
            connect,
        };

        self.sent_reliable.push(SentReliable {
            channel: 0xFF,
            sequence,
            command: command.clone(),
            payload: Vec::new(),
            sent_time: 0,
            first_sent_time: 0,
            rto: self.current_rto(),
            attempts: 1,
            needs_retransmit: false,
        });

        vec![Datagram {
            header: self.protocol_header(0, false),
            commands: vec![DatagramCommand {
                command,
                payload: Vec::new(),
            }],
        }]
    }

    /// Queues a reliable payload on `channel`, fragmenting it when it is
    /// larger than one datagram's fragment payload.
    pub fn queue_reliable(&mut self, channel: u8, payload: &[u8]) -> CoreResult<()> {
        if self.state != ClientState::Connected {
            return Err(enet_error("cannot send reliable data while not connected"));
        }
        if payload.len() > MAXIMUM_PACKET_SIZE as usize {
            return Err(enet_error("packet exceeds the maximum packet size"));
        }
        let channel_index = channel as usize;
        if channel_index >= self.channels.len() {
            return Err(enet_error("invalid ENet channel"));
        }

        let fragment_capacity = self.fragment_capacity();
        if fragment_capacity == 0 {
            return Err(enet_error("MTU is too small for fragments"));
        }

        if payload.len() <= fragment_capacity {
            let chan = &mut self.channels[channel_index];
            chan.outgoing_reliable_seq = chan.outgoing_reliable_seq.wrapping_add(1);
            // Like ENet, a new reliable command resets the channel's
            // unreliable sequence counter.
            chan.outgoing_unreliable_seq = 0;
            let sequence = chan.outgoing_reliable_seq;
            chan.outgoing.push_back(Outgoing {
                command: Command::SendReliable {
                    header: CommandHeader {
                        command: CommandNumber::SendReliable as u8 | COMMAND_FLAG_ACKNOWLEDGE,
                        channel_id: channel,
                        reliable_sequence_number: sequence,
                    },
                    data_length: payload.len() as u16,
                },
                payload: payload.to_vec(),
                reliable: true,
            });
            return Ok(());
        }

        let fragment_count = payload.len().div_ceil(fragment_capacity);
        if fragment_count > MAXIMUM_FRAGMENT_COUNT as usize {
            return Err(enet_error("packet requires too many fragments"));
        }

        let chan = &mut self.channels[channel_index];
        chan.outgoing_unreliable_seq = 0;
        let start_sequence = chan.outgoing_reliable_seq.wrapping_add(1);
        for fragment_number in 0..fragment_count {
            chan.outgoing_reliable_seq = chan.outgoing_reliable_seq.wrapping_add(1);
            let sequence = chan.outgoing_reliable_seq;
            let offset = fragment_number * fragment_capacity;
            let length = (payload.len() - offset).min(fragment_capacity);
            chan.outgoing.push_back(Outgoing {
                command: Command::SendFragment {
                    header: CommandHeader {
                        command: CommandNumber::SendFragment as u8 | COMMAND_FLAG_ACKNOWLEDGE,
                        channel_id: channel,
                        reliable_sequence_number: sequence,
                    },
                    start_sequence_number: start_sequence,
                    data_length: length as u16,
                    fragment_count: fragment_count as u32,
                    fragment_number: fragment_number as u32,
                    total_length: payload.len() as u32,
                    fragment_offset: offset as u32,
                },
                payload: payload[offset..offset + length].to_vec(),
                reliable: true,
            });
        }
        Ok(())
    }

    /// Queues an unreliable payload. Unreliable packets that do not fit in a
    /// single command are rejected; ENet's `SEND_UNRELIABLE_FRAGMENT` path is
    /// not needed by the OpenSpades client.
    pub fn queue_unreliable(&mut self, channel: u8, payload: &[u8]) -> CoreResult<()> {
        if self.state != ClientState::Connected {
            return Err(enet_error(
                "cannot send unreliable data while not connected",
            ));
        }
        let channel_index = channel as usize;
        if channel_index >= self.channels.len() {
            return Err(enet_error("invalid ENet channel"));
        }
        let maximum = self.mtu.saturating_sub(4 + 8) as usize;
        if payload.len() > maximum {
            return Err(enet_error("unreliable payload does not fit in the MTU"));
        }

        let chan = &mut self.channels[channel_index];
        chan.outgoing_unreliable_seq = chan.outgoing_unreliable_seq.wrapping_add(1);
        let unreliable_sequence = chan.outgoing_unreliable_seq;
        let reliable_sequence = chan.outgoing_reliable_seq;
        chan.outgoing.push_back(Outgoing {
            command: Command::SendUnreliable {
                header: CommandHeader {
                    command: CommandNumber::SendUnreliable as u8,
                    channel_id: channel,
                    reliable_sequence_number: reliable_sequence,
                },
                unreliable_sequence_number: unreliable_sequence,
                data_length: payload.len() as u16,
            },
            payload: payload.to_vec(),
            reliable: false,
        });
        Ok(())
    }

    /// Queues a PING command (reliable, with the acknowledge flag).
    pub fn ping(&mut self) {
        if self.state != ClientState::Connected {
            return;
        }
        let sequence = self.next_control_sequence();
        self.control_queue.push_back(Outgoing {
            command: Command::Ping {
                header: CommandHeader {
                    command: CommandNumber::Ping as u8 | COMMAND_FLAG_ACKNOWLEDGE,
                    channel_id: 0xFF,
                    reliable_sequence_number: sequence,
                },
            },
            payload: Vec::new(),
            reliable: true,
        });
    }

    /// Begins a graceful disconnect. The DISCONNECT command is queued; the
    /// [`Event::Disconnected`] event is produced when the server acknowledges
    /// it (or immediately when called before the handshake completed).
    pub fn disconnect(&mut self) {
        match self.state {
            ClientState::Disconnected | ClientState::Zombie | ClientState::Disconnecting => {}
            ClientState::Connecting => {
                self.clear_transmit_queues();
                self.state = ClientState::Disconnected;
            }
            ClientState::Connected => {
                self.clear_transmit_queues();
                self.state = ClientState::Disconnecting;
                let sequence = self.next_control_sequence();
                let command = Command::Disconnect {
                    header: CommandHeader {
                        command: CommandNumber::Disconnect as u8 | COMMAND_FLAG_ACKNOWLEDGE,
                        channel_id: 0xFF,
                        reliable_sequence_number: sequence,
                    },
                    data: 0,
                };
                self.control_queue.push_back(Outgoing {
                    command,
                    payload: Vec::new(),
                    reliable: true,
                });
            }
        }
    }

    /// Drains asynchronous events (currently timeout disconnections).
    pub fn drain_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.pending_events)
    }

    /// Feeds one received datagram into the state machine.
    ///
    /// `now_ms` is the caller's monotonic millisecond clock. Invalid or
    /// unaddressable datagrams are ignored and yield no events.
    pub fn handle_datagram(&mut self, data: &[u8], now_ms: u64) -> Vec<Event> {
        let mut events = Vec::new();
        let Some((header, commands)) = self.decode_datagram(data) else {
            return events;
        };
        if !self.accepts_header(&header) {
            return events;
        }

        self.last_receive_time = now_ms;
        let sent_time = header.sent_time.unwrap_or(0);

        for (command, payload) in commands {
            let command_header = command.header();
            let should_ack = command_header.command & COMMAND_FLAG_ACKNOWLEDGE != 0;
            let accepted = self.process_command(command, &payload, now_ms, &mut events);
            if should_ack && accepted {
                self.queue_acknowledgement(
                    command_header.channel_id,
                    command_header.reliable_sequence_number,
                    sent_time,
                );
            }
        }

        events
    }

    /// Produces datagrams for everything currently sendable.
    ///
    /// This also retransmits unacknowledged reliable commands whose timeout
    /// expired and, on a fatal timeout, records an [`Event::Disconnected`]
    /// for [`EnetClient::drain_events`].
    pub fn poll_transmit(&mut self, now_ms: u64) -> Vec<Vec<u8>> {
        let timeout_events = self.check_timeouts(now_ms);
        self.pending_events.extend(timeout_events);
        self.maybe_queue_ping(now_ms);

        let mut datagrams = Vec::new();
        loop {
            let mut commands: Vec<DatagramCommand> = Vec::new();
            let mut size = 4usize; // protocol header

            while commands.len() < MAXIMUM_PACKET_COMMANDS {
                if self.acknowledgements.is_empty() {
                    break;
                }
                let command_size = 8;
                if size + command_size > self.mtu as usize {
                    break;
                }
                let ack = self.acknowledgements.pop_front().unwrap();
                commands.push(DatagramCommand {
                    command: ack.into_command(),
                    payload: Vec::new(),
                });
                size += command_size;
            }

            while commands.len() < MAXIMUM_PACKET_COMMANDS {
                let Some(item) = self.take_retransmit(now_ms, size) else {
                    break;
                };
                size += item.command.write().len() + item.payload.len();
                commands.push(item);
            }

            while commands.len() < MAXIMUM_PACKET_COMMANDS {
                let Some(item) = self.take_control(now_ms, size) else {
                    break;
                };
                size += item.command.write().len() + item.payload.len();
                commands.push(item);
            }

            while commands.len() < MAXIMUM_PACKET_COMMANDS {
                let Some(item) = self.take_channel(now_ms, size) else {
                    break;
                };
                size += item.command.write().len() + item.payload.len();
                commands.push(item);
            }

            if commands.is_empty() {
                break;
            }

            datagrams.push(self.encode_datagram(now_ms, commands));
        }

        datagrams
    }

    // ------------------------------------------------------------------
    // Incoming datagrams
    // ------------------------------------------------------------------

    fn decode_datagram(
        &mut self,
        data: &[u8],
    ) -> Option<(ProtocolHeader, Vec<(Command, Vec<u8>)>)> {
        let (header, header_size) = ProtocolHeader::parse(data).ok()?;
        let body = if header.compressed {
            let decoded = self
                .range_coder
                .decompress(&data[header_size..], self.mtu as usize);
            if decoded.is_empty() {
                return None;
            }
            decoded
        } else {
            data[header_size..].to_vec()
        };

        let mut commands = Vec::new();
        let mut position = 0usize;
        while position < body.len() {
            let (command, size) = Command::parse(&body[position..]).ok()?;
            let payload_length = command_payload_length(&command);
            let end = position + size + payload_length;
            if end > body.len() {
                return None;
            }
            commands.push((command, body[position + size..end].to_vec()));
            position = end;
        }

        Some((header, commands))
    }

    fn accepts_header(&self, header: &ProtocolHeader) -> bool {
        if matches!(self.state, ClientState::Disconnected | ClientState::Zombie) {
            return false;
        }
        if self.outgoing_peer_id < MAXIMUM_PEER_ID {
            header.peer_id == self.local_peer_id && header.session_id == self.incoming_session_id
        } else {
            // During the handshake the server addresses our advertised peer
            // ID; the CONNECT datagram itself uses MAXIMUM_PEER_ID.
            header.peer_id == self.local_peer_id || header.peer_id == MAXIMUM_PEER_ID
        }
    }

    fn process_command(
        &mut self,
        command: Command,
        payload: &[u8],
        now_ms: u64,
        events: &mut Vec<Event>,
    ) -> bool {
        match command {
            Command::Acknowledge {
                header,
                received_reliable_sequence_number,
                ..
            } => {
                self.handle_acknowledgement(
                    header.channel_id,
                    received_reliable_sequence_number,
                    now_ms,
                    events,
                );
                true
            }
            Command::VerifyConnect { verify, .. } => {
                self.handle_verify_connect(verify, now_ms, events)
            }
            Command::Connect { .. } => {
                // A client never accepts incoming CONNECT commands.
                false
            }
            Command::Disconnect { .. } => {
                if !matches!(self.state, ClientState::Disconnected | ClientState::Zombie) {
                    self.clear_transmit_queues();
                    self.state = ClientState::Disconnected;
                    events.push(Event::Disconnected);
                }
                true
            }
            Command::Ping { .. } => self.state == ClientState::Connected,
            Command::SendReliable {
                header,
                data_length,
            } => {
                let accepted = self.state == ClientState::Connected
                    && payload.len() == data_length as usize
                    && (header.channel_id as usize) < self.channels.len();
                if accepted {
                    let channel = self.channels.get_mut(header.channel_id as usize).unwrap();
                    Self::receive_reliable(
                        header.channel_id,
                        channel,
                        header.reliable_sequence_number,
                        payload.to_vec(),
                        events,
                    );
                }
                accepted
            }
            Command::SendUnreliable {
                header,
                unreliable_sequence_number,
                data_length,
            } => {
                let accepted = self.state == ClientState::Connected
                    && payload.len() == data_length as usize
                    && (header.channel_id as usize) < self.channels.len();
                if accepted {
                    let channel = self.channels.get_mut(header.channel_id as usize).unwrap();
                    Self::receive_unreliable(
                        header.channel_id,
                        channel,
                        header.reliable_sequence_number,
                        unreliable_sequence_number,
                        payload.to_vec(),
                        events,
                    );
                }
                accepted
            }
            Command::SendUnsequenced {
                header,
                data_length,
                ..
            } => {
                let accepted = self.state == ClientState::Connected
                    && payload.len() == data_length as usize
                    && (header.channel_id as usize) < self.channels.len();
                if accepted {
                    events.push(Event::Packet {
                        channel: header.channel_id,
                        data: payload.to_vec(),
                    });
                }
                accepted
            }
            Command::SendFragment {
                header,
                start_sequence_number,
                data_length,
                fragment_count,
                fragment_number,
                total_length,
                fragment_offset,
            } => {
                let accepted = self.state == ClientState::Connected
                    && payload.len() == data_length as usize
                    && (header.channel_id as usize) < self.channels.len();
                if accepted {
                    let channel = self.channels.get_mut(header.channel_id as usize).unwrap();
                    Self::receive_fragment(
                        header.channel_id,
                        channel,
                        start_sequence_number,
                        fragment_count,
                        fragment_number,
                        total_length,
                        fragment_offset,
                        payload,
                        events,
                    );
                }
                accepted
            }
            Command::BandwidthLimit { .. } | Command::ThrottleConfigure { .. } => {
                self.state == ClientState::Connected
            }
        }
    }

    fn handle_verify_connect(
        &mut self,
        verify: VerifyConnect,
        now_ms: u64,
        events: &mut Vec<Event>,
    ) -> bool {
        if self.state != ClientState::Connecting {
            // A duplicate VERIFY_CONNECT still carries the acknowledge flag.
            return true;
        }

        let channel_count = verify.channel_count;
        let valid = (1..=255).contains(&channel_count)
            && verify.connect_id == self.connect_id
            && verify.packet_throttle_interval == 5000
            && verify.packet_throttle_acceleration == 2
            && verify.packet_throttle_deceleration == 2;
        if !valid {
            self.state = ClientState::Disconnected;
            self.clear_transmit_queues();
            events.push(Event::Disconnected);
            return false;
        }

        // ENet removes the CONNECT command when VERIFY_CONNECT arrives.
        self.sent_reliable
            .retain(|sent| !matches!(sent.command, Command::Connect { .. }));

        self.outgoing_peer_id = verify.outgoing_peer_id & MAXIMUM_PEER_ID;
        self.incoming_session_id = verify.incoming_session_id as u16;
        self.outgoing_session_id = verify.outgoing_session_id as u16;

        if (channel_count as usize) < self.channels.len() {
            self.channels.truncate(channel_count as usize);
        }

        let negotiated_mtu = verify.mtu.clamp(MINIMUM_MTU, MAXIMUM_MTU);
        self.mtu = self.mtu.min(negotiated_mtu);
        let negotiated_window = verify
            .window_size
            .clamp(MINIMUM_WINDOW_SIZE, MAXIMUM_WINDOW_SIZE);
        self.window_size = self.window_size.min(negotiated_window);

        self.state = ClientState::Connected;
        self.last_receive_time = now_ms;
        events.push(Event::Connected);
        true
    }

    fn handle_acknowledgement(
        &mut self,
        channel: u8,
        sequence: u16,
        now_ms: u64,
        events: &mut Vec<Event>,
    ) {
        let Some(index) = self
            .sent_reliable
            .iter()
            .position(|sent| sent.channel == channel && sent.sequence == sequence)
        else {
            return;
        };
        let sent = self.sent_reliable.remove(index);

        let rtt = now_ms.saturating_sub(sent.sent_time).max(1);
        self.update_round_trip_time(rtt);
        self.last_receive_time = now_ms;

        if matches!(sent.command, Command::Disconnect { .. })
            && self.state == ClientState::Disconnecting
        {
            self.state = ClientState::Disconnected;
            events.push(Event::Disconnected);
        }
    }

    fn queue_acknowledgement(&mut self, channel: u8, sequence: u16, sent_time: u16) {
        if self
            .acknowledgements
            .iter()
            .any(|ack| ack.channel == channel && ack.sequence == sequence)
        {
            return;
        }
        self.acknowledgements.push_back(PendingAck {
            channel,
            sequence,
            sent_time,
        });
    }

    // ------------------------------------------------------------------
    // Incoming channels
    // ------------------------------------------------------------------

    fn receive_reliable(
        channel_id: u8,
        channel: &mut Channel,
        sequence: u16,
        payload: Vec<u8>,
        events: &mut Vec<Event>,
    ) {
        if !sequence_is_newer(sequence, channel.incoming_reliable_seq) {
            return;
        }
        if sequence.wrapping_sub(channel.incoming_reliable_seq) as usize > RELIABLE_WINDOW_SIZE {
            return;
        }
        channel.pending_reliable.insert(sequence, payload);
        Self::drain_reliable(channel_id, channel, events);
    }

    fn receive_fragment(
        channel_id: u8,
        channel: &mut Channel,
        start_sequence_number: u16,
        fragment_count: u32,
        fragment_number: u32,
        total_length: u32,
        fragment_offset: u32,
        payload: &[u8],
        events: &mut Vec<Event>,
    ) {
        if fragment_count == 0
            || fragment_count > MAXIMUM_FRAGMENT_COUNT
            || fragment_number >= fragment_count
            || total_length > MAXIMUM_PACKET_SIZE
            || fragment_offset >= total_length
            || payload.len() as u32 > total_length - fragment_offset
        {
            return;
        }
        if !sequence_is_newer(start_sequence_number, channel.incoming_reliable_seq) {
            return;
        }
        if start_sequence_number.wrapping_sub(channel.incoming_reliable_seq) as usize
            > RELIABLE_WINDOW_SIZE
        {
            return;
        }

        let mut completed = None;
        {
            let assembly = channel
                .assemblies
                .entry(start_sequence_number)
                .or_insert_with(|| FragmentAssembly {
                    fragment_count,
                    total_length,
                    data: vec![0u8; total_length as usize],
                    received: vec![false; fragment_count as usize],
                    received_count: 0,
                });

            if assembly.fragment_count != fragment_count || assembly.total_length != total_length {
                return;
            }

            let index = fragment_number as usize;
            if !assembly.received[index] {
                assembly.received[index] = true;
                assembly.received_count += 1;
                let start = fragment_offset as usize;
                assembly.data[start..start + payload.len()].copy_from_slice(payload);
            }

            if assembly.received_count == fragment_count {
                completed = Some(start_sequence_number);
            }
        }

        if let Some(start) = completed {
            if let Some(assembly) = channel.assemblies.remove(&start) {
                channel
                    .completed_assemblies
                    .insert(start, (assembly.fragment_count, assembly.data));
            }
        }

        Self::drain_reliable(channel_id, channel, events);
    }

    fn receive_unreliable(
        channel_id: u8,
        channel: &mut Channel,
        reliable_sequence: u16,
        unreliable_sequence: u16,
        payload: Vec<u8>,
        events: &mut Vec<Event>,
    ) {
        if reliable_sequence != channel.incoming_reliable_seq {
            if !sequence_is_newer(reliable_sequence, channel.incoming_reliable_seq) {
                return;
            }
            channel
                .pending_unreliable
                .insert((reliable_sequence, unreliable_sequence), payload);
            return;
        }
        if !sequence_is_newer(unreliable_sequence, channel.incoming_unreliable_seq) {
            return;
        }
        channel.incoming_unreliable_seq = unreliable_sequence;
        events.push(Event::Packet {
            channel: channel_id,
            data: payload,
        });
        Self::drain_unreliable(channel_id, channel, events);
    }

    fn drain_reliable(channel_id: u8, channel: &mut Channel, events: &mut Vec<Event>) {
        loop {
            let next = channel.incoming_reliable_seq.wrapping_add(1);

            if let Some((fragment_count, data)) = channel.completed_assemblies.remove(&next) {
                channel.incoming_reliable_seq =
                    next.wrapping_add(fragment_count.saturating_sub(1) as u16);
                channel.incoming_unreliable_seq = 0;
                events.push(Event::Packet {
                    channel: channel_id,
                    data,
                });
                Self::drain_unreliable(channel_id, channel, events);
                continue;
            }

            if let Some(data) = channel.pending_reliable.remove(&next) {
                channel.incoming_reliable_seq = next;
                channel.incoming_unreliable_seq = 0;
                events.push(Event::Packet {
                    channel: channel_id,
                    data,
                });
                Self::drain_unreliable(channel_id, channel, events);
                continue;
            }

            break;
        }
    }

    fn drain_unreliable(channel_id: u8, channel: &mut Channel, events: &mut Vec<Event>) {
        loop {
            let key = channel
                .pending_unreliable
                .keys()
                .find(|(reliable, unreliable)| {
                    *reliable == channel.incoming_reliable_seq
                        && sequence_is_newer(*unreliable, channel.incoming_unreliable_seq)
                })
                .copied();
            let Some(key) = key else {
                break;
            };
            let data = channel.pending_unreliable.remove(&key).unwrap();
            channel.incoming_unreliable_seq = key.1;
            events.push(Event::Packet {
                channel: channel_id,
                data,
            });
        }
    }

    // ------------------------------------------------------------------
    // Outgoing datagrams
    // ------------------------------------------------------------------

    fn check_timeouts(&mut self, now_ms: u64) -> Vec<Event> {
        let mut events = Vec::new();
        if !matches!(
            self.state,
            ClientState::Connecting | ClientState::Connected | ClientState::Disconnecting
        ) {
            return events;
        }

        let mut timed_out = false;
        for sent in &mut self.sent_reliable {
            if now_ms < sent.sent_time.saturating_add(sent.rto) {
                continue;
            }
            let elapsed = now_ms.saturating_sub(sent.first_sent_time);
            if elapsed >= self.timeout_ms || sent.attempts >= 10 {
                timed_out = true;
                break;
            }
            sent.rto = sent.rto.saturating_mul(2).min(60_000);
            sent.sent_time = now_ms;
            sent.attempts += 1;
            sent.needs_retransmit = true;
        }

        if timed_out {
            self.sent_reliable.clear();
            self.control_queue.clear();
            for channel in &mut self.channels {
                channel.outgoing.clear();
            }
            self.state = ClientState::Disconnected;
            events.push(Event::Disconnected);
        }
        events
    }

    fn maybe_queue_ping(&mut self, now_ms: u64) {
        if self.state != ClientState::Connected || self.ping_interval_ms == 0 {
            return;
        }
        if !self.sent_reliable.is_empty()
            || !self.control_queue.is_empty()
            || self
                .channels
                .iter()
                .any(|channel| !channel.outgoing.is_empty())
        {
            return;
        }
        if now_ms.saturating_sub(self.last_receive_time) < self.ping_interval_ms {
            return;
        }
        let sequence = self.next_control_sequence();
        self.control_queue.push_back(Outgoing {
            command: Command::Ping {
                header: CommandHeader {
                    command: CommandNumber::Ping as u8 | COMMAND_FLAG_ACKNOWLEDGE,
                    channel_id: 0xFF,
                    reliable_sequence_number: sequence,
                },
            },
            payload: Vec::new(),
            reliable: true,
        });
    }

    fn take_retransmit(&mut self, _now_ms: u64, size: usize) -> Option<DatagramCommand> {
        let index = self
            .sent_reliable
            .iter()
            .position(|sent| sent.needs_retransmit)?;
        let command = self.sent_reliable[index].command.clone();
        let payload = self.sent_reliable[index].payload.clone();
        let command_size = command.write().len() + payload.len();
        if size + command_size > self.mtu as usize {
            return None;
        }
        self.sent_reliable[index].needs_retransmit = false;
        Some(DatagramCommand { command, payload })
    }

    fn take_control(&mut self, now_ms: u64, size: usize) -> Option<DatagramCommand> {
        let item = self.control_queue.front()?;
        let command_size = item.command.write().len() + item.payload.len();
        if size + command_size > self.mtu as usize {
            return None;
        }
        let item = self.control_queue.pop_front().unwrap();
        if item.reliable {
            let sequence = item.command.header().reliable_sequence_number;
            self.sent_reliable.push(SentReliable {
                channel: 0xFF,
                sequence,
                command: item.command.clone(),
                payload: item.payload.clone(),
                sent_time: now_ms,
                first_sent_time: now_ms,
                rto: self.current_rto(),
                attempts: 1,
                needs_retransmit: false,
            });
        }
        Some(DatagramCommand {
            command: item.command,
            payload: item.payload,
        })
    }

    fn take_channel(&mut self, now_ms: u64, size: usize) -> Option<DatagramCommand> {
        let channel_count = self.channels.len();
        for _ in 0..channel_count {
            let index = self.round_robin_channel % channel_count;
            self.round_robin_channel = (index + 1) % channel_count;

            let channel = &mut self.channels[index];
            let Some(item) = channel.outgoing.front() else {
                continue;
            };
            if item.reliable {
                let in_flight = self
                    .sent_reliable
                    .iter()
                    .filter(|sent| sent.channel == index as u8)
                    .count();
                if in_flight >= RELIABLE_WINDOW_SIZE {
                    continue;
                }
            }

            let command_size = item.command.write().len() + item.payload.len();
            if size + command_size > self.mtu as usize {
                continue;
            }

            let item = channel.outgoing.pop_front().unwrap();
            if item.reliable {
                let sequence = item.command.header().reliable_sequence_number;
                self.sent_reliable.push(SentReliable {
                    channel: index as u8,
                    sequence,
                    command: item.command.clone(),
                    payload: item.payload.clone(),
                    sent_time: now_ms,
                    first_sent_time: now_ms,
                    rto: self.current_rto(),
                    attempts: 1,
                    needs_retransmit: false,
                });
            }
            return Some(DatagramCommand {
                command: item.command,
                payload: item.payload,
            });
        }
        None
    }

    fn encode_datagram(&mut self, now_ms: u64, commands: Vec<DatagramCommand>) -> Vec<u8> {
        let mut body = Vec::new();
        for item in &commands {
            body.extend_from_slice(&item.command.write());
            body.extend_from_slice(&item.payload);
        }

        let mut header = self.protocol_header(now_ms, false);
        if self.compression && !body.is_empty() {
            let compressed = self.range_coder.compress_with_limit(&body, body.len());
            if !compressed.is_empty() && compressed.len() < body.len() {
                header.compressed = true;
                let mut wire = header.write(now_ms as u16);
                wire.extend_from_slice(&compressed);
                return wire;
            }
        }

        let mut wire = header.write(now_ms as u16);
        wire.extend_from_slice(&body);
        wire
    }

    fn protocol_header(&self, now_ms: u64, compressed: bool) -> ProtocolHeader {
        let (peer_id, session_id) = if self.outgoing_peer_id < MAXIMUM_PEER_ID {
            (self.outgoing_peer_id, self.outgoing_session_id)
        } else {
            (MAXIMUM_PEER_ID, 0)
        };
        ProtocolHeader {
            peer_id,
            session_id: session_id & (HEADER_SESSION_MASK >> HEADER_SESSION_SHIFT),
            sent_time: Some(now_ms as u16),
            compressed,
        }
    }

    fn fragment_capacity(&self) -> usize {
        // header (4) + SEND_FRAGMENT command header (4) + body (20)
        self.mtu.saturating_sub(28) as usize
    }

    fn next_control_sequence(&mut self) -> u16 {
        self.next_control_sequence = self.next_control_sequence.wrapping_add(1);
        self.next_control_sequence
    }

    fn current_rto(&self) -> u64 {
        (self.round_trip_time + 4 * self.round_trip_variance).max(1)
    }

    fn update_round_trip_time(&mut self, sample: u64) {
        if sample >= self.round_trip_time {
            let difference = sample - self.round_trip_time;
            self.round_trip_variance += difference / 4;
            self.round_trip_time += difference / 8;
        } else {
            let difference = self.round_trip_time - sample;
            self.round_trip_variance += difference / 4;
            self.round_trip_time -= difference / 8;
        }
    }

    fn clear_transmit_queues(&mut self) {
        self.control_queue.clear();
        self.sent_reliable.clear();
        self.acknowledgements.clear();
        for channel in &mut self.channels {
            channel.outgoing.clear();
            channel.pending_reliable.clear();
            channel.pending_unreliable.clear();
            channel.assemblies.clear();
            channel.completed_assemblies.clear();
        }
    }

    fn reset_session(&mut self) {
        self.outgoing_peer_id = MAXIMUM_PEER_ID;
        self.incoming_session_id = 0xFF;
        self.outgoing_session_id = 0xFF;
        self.next_control_sequence = 0;
        self.round_trip_time = DEFAULT_RTO_MS;
        self.round_trip_variance = 0;
        self.last_receive_time = 0;
        self.round_robin_channel = 0;
        self.pending_events.clear();
        self.clear_transmit_queues();
        self.channels = (0..self.channels.len())
            .map(|_| Channel::default())
            .collect();
    }
}

fn command_payload_length(command: &Command) -> usize {
    match command {
        Command::SendReliable { data_length, .. }
        | Command::SendUnreliable { data_length, .. }
        | Command::SendUnsequenced { data_length, .. }
        | Command::SendFragment { data_length, .. } => *data_length as usize,
        _ => 0,
    }
}

/// ENet's sequence comparison: a sequence is newer when it lies in the next
/// half of the 16-bit sequence space.
fn sequence_is_newer(sequence: u16, current: u16) -> bool {
    sequence != current && sequence.wrapping_sub(current) < 0x8000
}

fn enet_error(message: &'static str) -> CoreError {
    CoreError::new("RuntimeError", message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::ProtocolHeader;

    fn parse_wire(
        coder: &mut RangeCoder,
        data: &[u8],
    ) -> Option<(ProtocolHeader, Vec<(Command, Vec<u8>)>)> {
        let (header, header_size) = ProtocolHeader::parse(data).ok()?;
        let body = if header.compressed {
            coder.decompress(&data[header_size..], 64 * 1024)
        } else {
            data[header_size..].to_vec()
        };
        let mut commands = Vec::new();
        let mut position = 0usize;
        while position < body.len() {
            let (command, size) = Command::parse(&body[position..]).ok()?;
            let length = command_payload_length(&command);
            let end = position + size + length;
            if end > body.len() {
                return None;
            }
            commands.push((command, body[position + size..end].to_vec()));
            position = end;
        }
        Some((header, commands))
    }

    fn command_numbers(commands: &[(Command, Vec<u8>)]) -> Vec<CommandNumber> {
        commands
            .iter()
            .filter_map(|(command, _)| command.header().number())
            .collect()
    }

    struct FakeServer {
        local_peer_id: u16,
        client_peer_id: Option<u16>,
        connect_id: Option<u32>,
        mtu: u32,
        connected: bool,
        disconnected: bool,
        next_control_sequence: u16,
        received_reliable: Vec<(u8, Vec<u8>)>,
        received_unreliable: Vec<(u8, Vec<u8>)>,
        acknowledged: Vec<(u8, u16)>,
        fragments: BTreeMap<u16, (u32, u32, Vec<u8>, Vec<bool>, u32)>,
        coder: RangeCoder,
    }

    impl FakeServer {
        fn new(local_peer_id: u16) -> Self {
            Self {
                local_peer_id,
                client_peer_id: None,
                connect_id: None,
                mtu: MINIMUM_MTU,
                connected: false,
                disconnected: false,
                next_control_sequence: 0,
                received_reliable: Vec::new(),
                received_unreliable: Vec::new(),
                acknowledged: Vec::new(),
                fragments: BTreeMap::new(),
                coder: RangeCoder::new(),
            }
        }

        fn header(&self, compressed: bool) -> ProtocolHeader {
            ProtocolHeader {
                peer_id: self.client_peer_id.unwrap_or(MAXIMUM_PEER_ID),
                session_id: 0,
                sent_time: Some(0),
                compressed,
            }
        }

        fn encode(&self, commands: Vec<DatagramCommand>) -> Vec<u8> {
            let body: Vec<u8> = commands
                .iter()
                .flat_map(|item| {
                    let mut bytes = item.command.write();
                    bytes.extend_from_slice(&item.payload);
                    bytes
                })
                .collect();
            let mut wire = self.header(false).write(0);
            wire.extend_from_slice(&body);
            wire
        }

        fn ack(&self, channel: u8, sequence: u16, sent_time: u16) -> Vec<u8> {
            let command = Command::Acknowledge {
                header: CommandHeader {
                    command: CommandNumber::Acknowledge as u8,
                    channel_id: channel,
                    reliable_sequence_number: sequence,
                },
                received_reliable_sequence_number: sequence,
                received_sent_time: sent_time,
            };
            self.encode(vec![DatagramCommand {
                command,
                payload: Vec::new(),
            }])
        }

        fn handle(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
            let Some((header, commands)) = parse_wire(&mut self.coder, data) else {
                return Vec::new();
            };
            let sent_time = header.sent_time.unwrap_or(0);
            let mut responses = Vec::new();

            for (command, payload) in commands {
                let command_header = command.header();
                let needs_ack = command_header.command & COMMAND_FLAG_ACKNOWLEDGE != 0;

                match &command {
                    Command::Connect { connect, .. } => {
                        self.client_peer_id = Some(connect.outgoing_peer_id);
                        self.connect_id = Some(connect.connect_id);
                        self.mtu = connect.mtu;
                        self.connected = true;
                        let verify = VerifyConnect {
                            outgoing_peer_id: self.local_peer_id,
                            incoming_session_id: 0,
                            outgoing_session_id: 0,
                            mtu: connect.mtu,
                            window_size: connect.window_size,
                            channel_count: connect.channel_count,
                            incoming_bandwidth: 0,
                            outgoing_bandwidth: 0,
                            packet_throttle_interval: connect.packet_throttle_interval,
                            packet_throttle_acceleration: connect.packet_throttle_acceleration,
                            packet_throttle_deceleration: connect.packet_throttle_deceleration,
                            connect_id: connect.connect_id,
                        };
                        self.next_control_sequence = self.next_control_sequence.wrapping_add(1);
                        let sequence = self.next_control_sequence;
                        let verify = Command::VerifyConnect {
                            header: CommandHeader {
                                command: CommandNumber::VerifyConnect as u8
                                    | COMMAND_FLAG_ACKNOWLEDGE,
                                channel_id: 0xFF,
                                reliable_sequence_number: sequence,
                            },
                            verify,
                        };
                        responses.push(self.encode(vec![DatagramCommand {
                            command: verify,
                            payload: Vec::new(),
                        }]));
                        continue;
                    }
                    Command::SendReliable {
                        header,
                        data_length,
                    } => {
                        assert_eq!(payload.len(), *data_length as usize);
                        self.received_reliable
                            .push((header.channel_id, payload.clone()));
                    }
                    Command::SendUnreliable {
                        header,
                        data_length,
                        ..
                    } => {
                        assert_eq!(payload.len(), *data_length as usize);
                        self.received_unreliable
                            .push((header.channel_id, payload.clone()));
                    }
                    Command::SendFragment {
                        header,
                        start_sequence_number,
                        fragment_count,
                        fragment_number,
                        total_length,
                        fragment_offset,
                        data_length,
                    } => {
                        assert_eq!(payload.len(), *data_length as usize);
                        let entry =
                            self.fragments
                                .entry(*start_sequence_number)
                                .or_insert_with(|| {
                                    (
                                        *fragment_count,
                                        *total_length,
                                        vec![0u8; *total_length as usize],
                                        vec![false; *fragment_count as usize],
                                        0,
                                    )
                                });
                        assert_eq!(entry.0, *fragment_count);
                        assert_eq!(entry.1, *total_length);
                        let index = *fragment_number as usize;
                        if !entry.3[index] {
                            entry.3[index] = true;
                            entry.4 += 1;
                            let start = *fragment_offset as usize;
                            entry.2[start..start + payload.len()].copy_from_slice(&payload);
                        }
                        if entry.4 == entry.0 {
                            let data = self.fragments.remove(start_sequence_number).unwrap().2;
                            self.received_reliable.push((header.channel_id, data));
                        }
                    }
                    Command::Acknowledge {
                        header,
                        received_reliable_sequence_number,
                        ..
                    } => {
                        self.acknowledged
                            .push((header.channel_id, *received_reliable_sequence_number));
                    }
                    Command::Disconnect { .. } => {
                        self.disconnected = true;
                    }
                    Command::Ping { .. } => {}
                    _ => {}
                }

                if needs_ack {
                    responses.push(self.ack(
                        command_header.channel_id,
                        command_header.reliable_sequence_number,
                        sent_time,
                    ));
                }
            }

            responses
        }

        fn send_reliable(&self, channel: u8, sequence: u16, payload: &[u8]) -> Vec<u8> {
            let command = Command::SendReliable {
                header: CommandHeader {
                    command: CommandNumber::SendReliable as u8 | COMMAND_FLAG_ACKNOWLEDGE,
                    channel_id: channel,
                    reliable_sequence_number: sequence,
                },
                data_length: payload.len() as u16,
            };
            self.encode(vec![DatagramCommand {
                command,
                payload: payload.to_vec(),
            }])
        }

        fn send_unreliable(
            &self,
            channel: u8,
            reliable_sequence: u16,
            unreliable_sequence: u16,
            payload: &[u8],
        ) -> Vec<u8> {
            let command = Command::SendUnreliable {
                header: CommandHeader {
                    command: CommandNumber::SendUnreliable as u8,
                    channel_id: channel,
                    reliable_sequence_number: reliable_sequence,
                },
                unreliable_sequence_number: unreliable_sequence,
                data_length: payload.len() as u16,
            };
            self.encode(vec![DatagramCommand {
                command,
                payload: payload.to_vec(),
            }])
        }

        fn send_fragments(
            &self,
            channel: u8,
            start_sequence: u16,
            payload: &[u8],
            fragment_size: usize,
        ) -> Vec<Vec<u8>> {
            let fragment_count = payload.len().div_ceil(fragment_size);
            let mut out = Vec::new();
            for fragment_number in 0..fragment_count {
                let offset = fragment_number * fragment_size;
                let length = (payload.len() - offset).min(fragment_size);
                let command = Command::SendFragment {
                    header: CommandHeader {
                        command: CommandNumber::SendFragment as u8 | COMMAND_FLAG_ACKNOWLEDGE,
                        channel_id: channel,
                        reliable_sequence_number: start_sequence
                            .wrapping_add(fragment_number as u16),
                    },
                    start_sequence_number: start_sequence,
                    data_length: length as u16,
                    fragment_count: fragment_count as u32,
                    fragment_number: fragment_number as u32,
                    total_length: payload.len() as u32,
                    fragment_offset: offset as u32,
                };
                out.push(self.encode(vec![DatagramCommand {
                    command,
                    payload: payload[offset..offset + length].to_vec(),
                }]));
            }
            out
        }

        fn send_disconnect(&self) -> Vec<u8> {
            let command = Command::Disconnect {
                header: CommandHeader {
                    command: CommandNumber::Disconnect as u8 | COMMAND_FLAG_ACKNOWLEDGE,
                    channel_id: 0xFF,
                    reliable_sequence_number: 99,
                },
                data: 0,
            };
            self.encode(vec![DatagramCommand {
                command,
                payload: Vec::new(),
            }])
        }
    }

    fn connected_pair() -> (EnetClient, FakeServer) {
        let mut client = EnetClient::new(3, 2, 576)
            .with_connect_id(0x1234_5678)
            .with_connect_data(0x0b75);
        let mut server = FakeServer::new(7);

        let datagrams = client.connect();
        assert_eq!(datagrams.len(), 1);
        let wire = datagrams[0].write(0);

        let mut coder = RangeCoder::new();
        let (header, commands) = parse_wire(&mut coder, &wire).unwrap();
        assert_eq!(header.peer_id, MAXIMUM_PEER_ID);
        assert_eq!(commands.len(), 1);
        match &commands[0].0 {
            Command::Connect { connect, .. } => {
                assert_eq!(connect.outgoing_peer_id, 3);
                assert_eq!(connect.channel_count, 2);
                assert_eq!(connect.mtu, 576);
                assert_eq!(connect.connect_id, 0x1234_5678);
                assert_eq!(connect.data, 0x0b75);
                assert_eq!(connect.window_size, MAXIMUM_WINDOW_SIZE);
            }
            other => panic!("expected CONNECT, got {other:?}"),
        }

        let responses = server.handle(&wire);
        assert_eq!(responses.len(), 1);
        let events = client.handle_datagram(&responses[0], 10);
        assert_eq!(events, vec![Event::Connected]);
        assert!(client.is_connected());
        assert_eq!(client.outgoing_peer_id(), 7);
        assert_eq!(client.mtu(), 576);

        // Flush the acknowledgement the client owes for VERIFY_CONNECT so the
        // tests start from a clean transmit queue.
        for acknowledgement in client.poll_transmit(11) {
            let _ = server.handle(&acknowledgement);
        }

        (client, server)
    }

    #[test]
    fn connect_handshake() {
        let (client, server) = connected_pair();
        assert_eq!(server.client_peer_id, Some(3));
        assert_eq!(server.connect_id, Some(0x1234_5678));
        assert!(server.connected);
        assert_eq!(client.channel_count(), 2);
    }

    #[test]
    fn reliable_delivery_and_ack() {
        let (mut client, mut server) = connected_pair();

        client.queue_reliable(0, b"hello").unwrap();
        let datagrams = client.poll_transmit(100);
        assert_eq!(datagrams.len(), 1);

        let mut coder = RangeCoder::new();
        let (_, commands) = parse_wire(&mut coder, &datagrams[0]).unwrap();
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].1, b"hello");
        assert!(matches!(commands[0].0, Command::SendReliable { .. }));

        let responses = server.handle(&datagrams[0]);
        assert_eq!(server.received_reliable, vec![(0, b"hello".to_vec())]);
        for response in responses {
            assert!(client.handle_datagram(&response, 110).is_empty());
        }

        // The acknowledgement emptied the in-flight window: no retransmit.
        client.set_ping_interval(0);
        assert!(client.poll_transmit(2_000).is_empty());
    }

    #[test]
    fn reliable_retransmission_until_ack() {
        let (mut client, mut server) = connected_pair();
        client.set_ping_interval(0);

        client.queue_reliable(0, b"retry me").unwrap();
        let first = client.poll_transmit(100);
        assert_eq!(first.len(), 1);

        let mut coder = RangeCoder::new();
        let (_, first_commands) = parse_wire(&mut coder, &first[0]).unwrap();
        let first_sequence = first_commands[0].0.header().reliable_sequence_number;

        // No acknowledgement yet: the same command is retransmitted at the
        // retransmission timeout.
        let retransmit = client.poll_transmit(600);
        assert_eq!(retransmit.len(), 1);
        let (_, retransmit_commands) = parse_wire(&mut coder, &retransmit[0]).unwrap();
        assert_eq!(
            retransmit_commands[0].0.header().reliable_sequence_number,
            first_sequence
        );
        assert_eq!(retransmit_commands[0].1, b"retry me");

        let acks = server.handle(&retransmit[0]);
        for ack in acks {
            assert!(client.handle_datagram(&ack, 610).is_empty());
        }
        assert!(client.poll_transmit(5_000).is_empty());
    }

    #[test]
    fn reliable_window_is_bounded_to_32() {
        let (mut client, mut server) = connected_pair();
        client.set_ping_interval(0);

        for index in 0..40u8 {
            client.queue_reliable(0, &[index]).unwrap();
        }

        let datagrams = client.poll_transmit(100);
        let mut coder = RangeCoder::new();
        let mut sent = 0usize;
        for datagram in &datagrams {
            let (_, commands) = parse_wire(&mut coder, datagram).unwrap();
            sent += commands
                .iter()
                .filter(|(command, _)| matches!(command, Command::SendReliable { .. }))
                .count();
        }
        assert_eq!(sent, RELIABLE_WINDOW_SIZE);

        // Acknowledge everything that went out, then the remaining eight are
        // released.
        for datagram in &datagrams {
            for ack in server.handle(datagram) {
                let _ = client.handle_datagram(&ack, 120);
            }
        }

        let datagrams = client.poll_transmit(200);
        let mut sent = 0usize;
        for datagram in &datagrams {
            let (_, commands) = parse_wire(&mut coder, datagram).unwrap();
            sent += commands
                .iter()
                .filter(|(command, _)| matches!(command, Command::SendReliable { .. }))
                .count();
        }
        assert_eq!(sent, 40 - RELIABLE_WINDOW_SIZE);
    }

    #[test]
    fn incoming_reliable_is_delivered_in_sequence() {
        let (mut client, mut server) = connected_pair();
        client.set_ping_interval(0);

        let first = server.send_reliable(0, 1, b"one");
        let third = server.send_reliable(0, 3, b"three");
        let second = server.send_reliable(0, 2, b"two");

        assert_eq!(
            client.handle_datagram(&first, 200),
            vec![Event::Packet {
                channel: 0,
                data: b"one".to_vec()
            }]
        );
        assert!(client.handle_datagram(&third, 210).is_empty());
        assert_eq!(
            client.handle_datagram(&second, 220),
            vec![
                Event::Packet {
                    channel: 0,
                    data: b"two".to_vec()
                },
                Event::Packet {
                    channel: 0,
                    data: b"three".to_vec()
                }
            ]
        );

        // Every received reliable command is acknowledged, including the one
        // that arrived out of order.
        for acknowledgement in client.poll_transmit(230) {
            let _ = server.handle(&acknowledgement);
        }
        for sequence in [1, 2, 3] {
            assert!(server.acknowledged.contains(&(0, sequence)));
        }
    }

    #[test]
    fn malformed_datagrams_are_ignored() {
        let (mut client, _server) = connected_pair();
        assert!(client.handle_datagram(&[], 300).is_empty());
        assert!(client.handle_datagram(&[0xFF], 300).is_empty());
        assert!(client.handle_datagram(&[0x00, 0x00], 300).is_empty());
    }

    #[test]
    fn unreliable_delivery() {
        let (mut client, server) = connected_pair();

        let first = server.send_unreliable(0, 0, 1, b"u1");
        let third = server.send_unreliable(0, 0, 3, b"u3");
        let second = server.send_unreliable(0, 0, 2, b"u2");

        assert_eq!(
            client.handle_datagram(&first, 300),
            vec![Event::Packet {
                channel: 0,
                data: b"u1".to_vec()
            }]
        );
        // ENet delivers a newer unreliable sequence immediately; a late older
        // sequence number is discarded.
        assert_eq!(
            client.handle_datagram(&third, 310),
            vec![Event::Packet {
                channel: 0,
                data: b"u3".to_vec()
            }]
        );
        assert!(client.handle_datagram(&second, 320).is_empty());
    }

    #[test]
    fn outgoing_fragmentation() {
        let (mut client, mut server) = connected_pair();
        client.set_ping_interval(0);

        let payload: Vec<u8> = (0..3_000).map(|index| (index % 251) as u8).collect();
        client.queue_reliable(1, &payload).unwrap();

        let datagrams = client.poll_transmit(100);
        assert!(datagrams.len() >= 6);

        let mut coder = RangeCoder::new();
        let mut assembled = vec![0u8; payload.len()];
        let mut seen = Vec::new();
        let mut start_sequence = None;
        let mut fragment_count = None;

        for datagram in &datagrams {
            let (_, commands) = parse_wire(&mut coder, datagram).unwrap();
            for (command, data) in commands {
                match command {
                    Command::SendFragment {
                        start_sequence_number,
                        fragment_count: count,
                        fragment_number,
                        total_length,
                        fragment_offset,
                        ..
                    } => {
                        assert_eq!(total_length as usize, payload.len());
                        if let Some(expected) = start_sequence {
                            assert_eq!(start_sequence_number, expected);
                        } else {
                            start_sequence = Some(start_sequence_number);
                        }
                        if let Some(expected) = fragment_count {
                            assert_eq!(count, expected);
                        } else {
                            fragment_count = Some(count);
                        }
                        seen.push(fragment_number);
                        let offset = fragment_offset as usize;
                        assembled[offset..offset + data.len()].copy_from_slice(&data);
                    }
                    other => panic!("expected SEND_FRAGMENT, got {other:?}"),
                }
            }
        }

        assert_eq!(assembled, payload);
        assert_eq!(seen.len(), fragment_count.unwrap() as usize);

        for datagram in &datagrams {
            let _ = server.handle(datagram);
        }
        assert_eq!(
            server.received_reliable.last().map(|(_, data)| data),
            Some(&payload)
        );
    }

    #[test]
    fn incoming_fragmentation_out_of_order() {
        let (mut client, server) = connected_pair();
        let payload: Vec<u8> = (0..1_300).map(|index| (index % 239) as u8).collect();
        let fragments = server.send_fragments(0, 1, &payload, 548);
        assert_eq!(fragments.len(), 3);

        assert!(client.handle_datagram(&fragments[2], 400).is_empty());
        assert!(client.handle_datagram(&fragments[0], 410).is_empty());
        assert_eq!(
            client.handle_datagram(&fragments[1], 420),
            vec![Event::Packet {
                channel: 0,
                data: payload
            }]
        );
    }

    #[test]
    fn compressed_datagrams_roundtrip() {
        let (mut client, mut server) = connected_pair();
        client.set_ping_interval(0);

        let payload = vec![b'A'; 400];
        client.queue_reliable(0, &payload).unwrap();
        let datagrams = client.poll_transmit(100);
        assert_eq!(datagrams.len(), 1);

        let (header, _) = ProtocolHeader::parse(&datagrams[0]).unwrap();
        assert!(header.compressed, "expected a compressed datagram");

        let responses = server.handle(&datagrams[0]);
        assert_eq!(server.received_reliable, vec![(0, payload)]);
        for response in responses {
            let _ = client.handle_datagram(&response, 110);
        }
    }

    #[test]
    fn client_initiated_disconnect() {
        let (mut client, mut server) = connected_pair();

        client.disconnect();
        assert_eq!(client.state(), ClientState::Disconnecting);

        let datagrams = client.poll_transmit(200);
        assert_eq!(datagrams.len(), 1);
        let mut coder = RangeCoder::new();
        let (_, commands) = parse_wire(&mut coder, &datagrams[0]).unwrap();
        assert_eq!(command_numbers(&commands), vec![CommandNumber::Disconnect]);
        assert!(commands[0].0.header().command & COMMAND_FLAG_ACKNOWLEDGE != 0);

        let responses = server.handle(&datagrams[0]);
        assert!(server.disconnected);
        let mut events = Vec::new();
        for response in responses {
            events.extend(client.handle_datagram(&response, 210));
        }
        assert_eq!(events, vec![Event::Disconnected]);
        assert_eq!(client.state(), ClientState::Disconnected);
        assert!(!client.is_connected());
    }

    #[test]
    fn server_initiated_disconnect_is_acknowledged() {
        let (mut client, server) = connected_pair();

        let wire = server.send_disconnect();
        assert_eq!(
            client.handle_datagram(&wire, 300),
            vec![Event::Disconnected]
        );
        assert_eq!(client.state(), ClientState::Disconnected);

        // The acknowledgement queued for the DISCONNECT is still transmitted.
        let datagrams = client.poll_transmit(310);
        let mut coder = RangeCoder::new();
        let mut saw_ack = false;
        for datagram in &datagrams {
            let (_, commands) = parse_wire(&mut coder, datagram).unwrap();
            saw_ack |= commands
                .iter()
                .any(|(command, _)| matches!(command, Command::Acknowledge { .. }));
        }
        assert!(saw_ack);
    }

    #[test]
    fn timeout_disconnects() {
        let (mut client, _server) = connected_pair();
        client.set_ping_interval(0);

        client.queue_reliable(0, b"lost forever").unwrap();
        assert_eq!(client.poll_transmit(100).len(), 1);

        let _ = client.poll_transmit(31_000);
        assert_eq!(client.drain_events(), vec![Event::Disconnected]);
        assert_eq!(client.state(), ClientState::Disconnected);
        assert!(!client.is_connected());
    }

    #[test]
    fn ping_is_queued_when_idle() {
        let (mut client, mut server) = connected_pair();
        client.set_ping_interval(100);

        let datagrams = client.poll_transmit(1_000);
        assert_eq!(datagrams.len(), 1);
        let mut coder = RangeCoder::new();
        let (_, commands) = parse_wire(&mut coder, &datagrams[0]).unwrap();
        assert_eq!(command_numbers(&commands), vec![CommandNumber::Ping]);

        let responses = server.handle(&datagrams[0]);
        assert_eq!(responses.len(), 1);
        let (_, commands) = parse_wire(&mut coder, &responses[0]).unwrap();
        assert_eq!(command_numbers(&commands), vec![CommandNumber::Acknowledge]);
    }
}
