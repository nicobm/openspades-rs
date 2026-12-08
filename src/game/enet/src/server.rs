//! ENet server transport.
//!
//! This is the server half of the protocol implemented by [`crate::client`],
//! built on a plain [`std::net::UdpSocket`]. One [`EnetServer`] owns the socket
//! and a per-peer state machine: the CONNECT / VERIFY_CONNECT handshake, the
//! reliable channels with acknowledgements and retransmission, unreliable
//! sequencing, fragmentation/reassembly, range-coder compression, PING and
//! DISCONNECT.
//!
//! The type performs the UDP I/O itself. A server loop calls
//! [`EnetServer::service`] to receive datagrams (and process retransmit
//! timeouts), handles the returned [`ServerEvent`]s, queues application data
//! with [`EnetServer::queue_reliable`] / [`EnetServer::queue_unreliable`] and
//! then calls [`EnetServer::flush`] to send everything that is ready:
//!
//! ```ignore
//! loop {
//!     let events = server.service(now_ms)?;
//!     for event in events { /* Connected / Receive / Disconnected */ }
//!     server.queue_reliable(peer, 0, b"hello")?;
//!     server.flush(now_ms)?;
//! }
//! ```
//!
//! Peer IDs, session IDs and connect IDs follow `enet_protocol_handle_connect`
//! in the C library so multiple peers (all of which use outgoing peer ID 0 on
//! their own side) are addressed correctly.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};

use osp_core::error::{CoreError, CoreResult};

use crate::protocol::{
    COMMAND_FLAG_ACKNOWLEDGE, Command, CommandHeader, CommandNumber, Connect, DatagramCommand,
    HEADER_SESSION_MASK, HEADER_SESSION_SHIFT, MAXIMUM_MTU, MAXIMUM_PACKET_COMMANDS,
    MAXIMUM_PEER_ID, MAXIMUM_WINDOW_SIZE, MINIMUM_MTU, MINIMUM_WINDOW_SIZE, ProtocolHeader,
    VerifyConnect,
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

/// Default connection timeout (`ENET_PEER_TIMEOUT_MAXIMUM`).
pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;

/// The MTU an ENet host advertises by default (`ENET_HOST_DEFAULT_MTU`).
pub const SERVER_MTU: u32 = 1400;

/// Protocol version carried in the CONNECT `data` field for AoS 0.75.
pub const PROTOCOL_VERSION_075: u32 = 3;

/// Where a peer is in the connection life cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerState {
    /// VERIFY_CONNECT has been sent; waiting for the client's acknowledgement.
    AcknowledgingConnect,
    Connected,
    Disconnecting,
}

/// Events produced by [`EnetServer::service`] / [`EnetServer::handle_datagram`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerEvent {
    Connected {
        peer: u16,
        addr: SocketAddr,
    },
    Disconnected {
        peer: u16,
    },
    Receive {
        peer: u16,
        channel: u8,
        data: Vec<u8>,
    },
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
    pending_reliable: BTreeMap<u16, Vec<u8>>,
    pending_unreliable: BTreeMap<(u16, u16), Vec<u8>>,
    assemblies: BTreeMap<u16, FragmentAssembly>,
    completed_assemblies: BTreeMap<u16, (u32, Vec<u8>)>,
}

#[derive(Debug)]
struct Peer {
    id: u16,
    addr: SocketAddr,
    /// The client's advertised peer ID (`CONNECT.outgoingPeerID`); datagrams
    /// sent to the client carry it in their protocol header.
    client_peer_id: u16,
    /// Session ID expected in datagrams received from the client.
    incoming_session_id: u16,
    /// Session ID written in datagrams sent to the client.
    outgoing_session_id: u16,
    mtu: u32,
    state: PeerState,
    channels: Vec<Channel>,
    control_queue: VecDeque<Outgoing>,
    sent_reliable: Vec<SentReliable>,
    acknowledgements: VecDeque<PendingAck>,
    next_control_sequence: u16,
    round_trip_time: u64,
    round_trip_variance: u64,
    last_receive_time: u64,
    compression: bool,
    round_robin_channel: usize,
}

impl Peer {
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

    fn take_retransmit(&mut self, size: usize) -> Option<DatagramCommand> {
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
        if channel_count == 0 {
            return None;
        }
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
}

/// A UDP ENet server endpoint.
pub struct EnetServer {
    socket: UdpSocket,
    peers: BTreeMap<u16, Peer>,
    addr_to_peer: HashMap<SocketAddr, u16>,
    max_peers: usize,
    compressor: RangeCoder,
    decompressor: RangeCoder,
    compression: bool,
}

impl EnetServer {
    /// Binds the UDP socket and creates a server accepting up to `max_peers`
    /// simultaneous peers. The socket is put into non-blocking mode.
    pub fn bind(addr: impl ToSocketAddrs, max_peers: usize) -> CoreResult<Self> {
        let socket = UdpSocket::bind(addr)?;
        socket.set_nonblocking(true)?;
        Ok(Self::from_socket(socket, max_peers))
    }

    /// Creates a server on an already bound socket.
    pub fn from_socket(socket: UdpSocket, max_peers: usize) -> Self {
        Self {
            socket,
            peers: BTreeMap::new(),
            addr_to_peer: HashMap::new(),
            max_peers: max_peers.clamp(1, 128),
            compressor: RangeCoder::new(),
            decompressor: RangeCoder::new(),
            compression: true,
        }
    }

    pub fn local_addr(&self) -> CoreResult<SocketAddr> {
        Ok(self.socket.local_addr()?)
    }

    /// Enables or disables range-coder compression (enabled by default).
    pub fn set_compression(&mut self, enabled: bool) {
        self.compression = enabled;
    }

    pub fn peer_count(&self) -> usize {
        self.peers.len()
    }

    /// Snapshot of `(peer id, address)` for every connected peer.
    pub fn peers(&self) -> Vec<(u16, SocketAddr)> {
        self.peers
            .iter()
            .map(|(&id, peer)| (id, peer.addr))
            .collect()
    }

    pub fn peer_addr(&self, peer: u16) -> Option<SocketAddr> {
        self.peers.get(&peer).map(|peer| peer.addr)
    }

    pub fn is_connected(&self, peer: u16) -> bool {
        self.peers
            .get(&peer)
            .map(|peer| peer.state == PeerState::Connected)
            .unwrap_or(false)
    }

    /// Receives every queued datagram, processes it, checks retransmit and
    /// connection timeouts, and returns the resulting events.
    pub fn service(&mut self, now_ms: u64) -> CoreResult<Vec<ServerEvent>> {
        let mut events = Vec::new();
        let mut buffer = vec![0u8; 65536];
        loop {
            match self.socket.recv_from(&mut buffer) {
                Ok((length, addr)) => {
                    events.extend(self.handle_datagram(&buffer[..length], addr, now_ms));
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(CoreError::from(error)),
            }
        }
        self.check_timeouts(now_ms, &mut events);
        Ok(events)
    }

    /// Queues a reliable payload on `channel` for `peer`, fragmenting it when
    /// it is larger than one datagram's fragment payload.
    pub fn queue_reliable(&mut self, peer: u16, channel: u8, payload: &[u8]) -> CoreResult<()> {
        let Some(peer) = self.peers.get_mut(&peer) else {
            return Err(enet_error("unknown ENet peer"));
        };
        if peer.state != PeerState::Connected {
            return Err(enet_error("peer is not connected"));
        }
        if payload.len() > MAXIMUM_PACKET_SIZE as usize {
            return Err(enet_error("packet exceeds the maximum packet size"));
        }
        let channel_index = channel as usize;
        if channel_index >= peer.channels.len() {
            return Err(enet_error("invalid ENet channel"));
        }
        let fragment_capacity = peer.fragment_capacity();
        if fragment_capacity == 0 {
            return Err(enet_error("MTU is too small for fragments"));
        }

        if payload.len() <= fragment_capacity {
            let chan = &mut peer.channels[channel_index];
            chan.outgoing_reliable_seq = chan.outgoing_reliable_seq.wrapping_add(1);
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

        let chan = &mut peer.channels[channel_index];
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

    /// Queues an unreliable payload. Unreliable packets must fit in one
    /// datagram; `SEND_UNRELIABLE_FRAGMENT` is not used by AoS.
    pub fn queue_unreliable(&mut self, peer: u16, channel: u8, payload: &[u8]) -> CoreResult<()> {
        let Some(peer) = self.peers.get_mut(&peer) else {
            return Err(enet_error("unknown ENet peer"));
        };
        if peer.state != PeerState::Connected {
            return Err(enet_error("peer is not connected"));
        }
        let channel_index = channel as usize;
        if channel_index >= peer.channels.len() {
            return Err(enet_error("invalid ENet channel"));
        }
        let maximum = peer.mtu.saturating_sub(4 + 8) as usize;
        if payload.len() > maximum {
            return Err(enet_error("unreliable payload does not fit in the MTU"));
        }

        let chan = &mut peer.channels[channel_index];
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

    /// Starts a graceful disconnect. `Disconnected` is produced when the
    /// client acknowledges the DISCONNECT command or the peer times out.
    pub fn disconnect(&mut self, peer: u16) {
        let Some(entry) = self.peers.get_mut(&peer) else {
            return;
        };
        if entry.state == PeerState::Disconnecting {
            return;
        }
        entry.state = PeerState::Disconnecting;
        let sequence = entry.next_control_sequence();
        entry.control_queue.push_back(Outgoing {
            command: Command::Disconnect {
                header: CommandHeader {
                    command: CommandNumber::Disconnect as u8 | COMMAND_FLAG_ACKNOWLEDGE,
                    channel_id: 0xFF,
                    reliable_sequence_number: sequence,
                },
                data: 0,
            },
            payload: Vec::new(),
            reliable: true,
        });
    }

    /// Produces the datagrams that are ready to send, without sending them.
    pub fn poll_transmit(&mut self, now_ms: u64) -> Vec<(SocketAddr, Vec<u8>)> {
        let mut datagrams = Vec::new();
        let Self {
            peers, compressor, ..
        } = self;
        for peer in peers.values_mut() {
            loop {
                let mut commands: Vec<DatagramCommand> = Vec::new();
                let mut size = 4usize; // protocol header

                while commands.len() < MAXIMUM_PACKET_COMMANDS {
                    if peer.acknowledgements.is_empty() {
                        break;
                    }
                    if size + 8 > peer.mtu as usize {
                        break;
                    }
                    let ack = peer.acknowledgements.pop_front().unwrap();
                    commands.push(DatagramCommand {
                        command: ack.into_command(),
                        payload: Vec::new(),
                    });
                    size += 8;
                }

                while commands.len() < MAXIMUM_PACKET_COMMANDS {
                    let Some(item) = peer.take_retransmit(size) else {
                        break;
                    };
                    size += item.command.write().len() + item.payload.len();
                    commands.push(item);
                }

                while commands.len() < MAXIMUM_PACKET_COMMANDS {
                    let Some(item) = peer.take_control(now_ms, size) else {
                        break;
                    };
                    size += item.command.write().len() + item.payload.len();
                    commands.push(item);
                }

                while commands.len() < MAXIMUM_PACKET_COMMANDS {
                    let Some(item) = peer.take_channel(now_ms, size) else {
                        break;
                    };
                    size += item.command.write().len() + item.payload.len();
                    commands.push(item);
                }

                if commands.is_empty() {
                    break;
                }

                let wire = encode_peer_datagram(peer, now_ms, commands, compressor);
                datagrams.push((peer.addr, wire));
            }
        }
        datagrams
    }

    /// Sends everything [`EnetServer::poll_transmit`] produces and returns the
    /// number of datagrams written.
    pub fn flush(&mut self, now_ms: u64) -> CoreResult<usize> {
        let datagrams = self.poll_transmit(now_ms);
        let mut sent = 0usize;
        for (addr, wire) in datagrams {
            match self.socket.send_to(&wire, addr) {
                Ok(_) => sent += 1,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return Err(CoreError::from(error)),
            }
        }
        Ok(sent)
    }

    /// Processes one received datagram. `addr` is the UDP source address,
    /// which identifies the peer once the CONNECT handshake completed.
    pub fn handle_datagram(
        &mut self,
        data: &[u8],
        addr: SocketAddr,
        now_ms: u64,
    ) -> Vec<ServerEvent> {
        let mut events = Vec::new();
        let Some((header, commands)) = self.decode_datagram(data) else {
            return events;
        };

        let Some(peer_id) = self.addr_to_peer.get(&addr).copied() else {
            let connect = commands.iter().find_map(|(command, _)| match command {
                Command::Connect { connect, .. } => Some(*connect),
                _ => None,
            });
            if let Some(connect) = connect {
                self.accept_connect(addr, &connect, now_ms, &mut events);
            }
            return events;
        };

        {
            let Some(peer) = self.peers.get(&peer_id) else {
                return events;
            };
            // Datagrams are addressed to the server-side peer ID and carry
            // the server's expected session ID.
            if header.peer_id != peer.id || header.session_id != peer.incoming_session_id {
                return events;
            }
        }
        if let Some(peer) = self.peers.get_mut(&peer_id) {
            peer.last_receive_time = now_ms;
        }

        let sent_time = header.sent_time.unwrap_or(0);
        let mut disconnect_peer = false;

        for (command, payload) in commands {
            let command_header = command.header();
            let should_ack = command_header.command & COMMAND_FLAG_ACKNOWLEDGE != 0;
            let accepted = self.process_peer_command(
                peer_id,
                command,
                &payload,
                now_ms,
                &mut events,
                &mut disconnect_peer,
            );
            if should_ack && accepted {
                if let Some(peer) = self.peers.get_mut(&peer_id) {
                    peer.queue_acknowledgement(
                        command_header.channel_id,
                        command_header.reliable_sequence_number,
                        sent_time,
                    );
                }
            }
            if disconnect_peer {
                break;
            }
        }

        if disconnect_peer {
            // ENet answers DISCONNECT before dropping the peer so the remote
            // side can leave its DISCONNECTING state immediately.
            self.send_peer_acknowledgements(peer_id, now_ms);
            self.remove_peer(peer_id, &mut events);
        }
        events
    }

    /// Sends the peer's pending acknowledgements without touching its reliable
    /// data queues (used on the final DISCONNECT).
    fn send_peer_acknowledgements(&mut self, peer_id: u16, now_ms: u64) {
        let Self {
            peers,
            compressor,
            socket,
            ..
        } = self;
        let Some(peer) = peers.get_mut(&peer_id) else {
            return;
        };
        while !peer.acknowledgements.is_empty() {
            let mut commands = Vec::new();
            let mut size = 4usize;
            while let Some(ack) = peer.acknowledgements.pop_front() {
                if commands.len() >= MAXIMUM_PACKET_COMMANDS || size + 8 > peer.mtu as usize {
                    peer.acknowledgements.push_front(ack);
                    break;
                }
                size += 8;
                commands.push(DatagramCommand {
                    command: ack.into_command(),
                    payload: Vec::new(),
                });
            }
            if commands.is_empty() {
                break;
            }
            let wire = encode_peer_datagram(peer, now_ms, commands, compressor);
            let _ = socket.send_to(&wire, peer.addr);
        }
    }

    // ------------------------------------------------------------------
    // Connection handling
    // ------------------------------------------------------------------

    fn allocate_peer_id(&self) -> Option<u16> {
        (0..self.max_peers as u16).find(|id| !self.peers.contains_key(id))
    }

    fn accept_connect(
        &mut self,
        addr: SocketAddr,
        connect: &Connect,
        now_ms: u64,
        events: &mut Vec<ServerEvent>,
    ) -> Option<u16> {
        if connect.data != PROTOCOL_VERSION_075 {
            return None;
        }
        if !(1..=255).contains(&connect.channel_count) {
            return None;
        }
        // An address that is already connected is either a CONNECT retransmit
        // or a second connection attempt; ignore it either way.
        if self.addr_to_peer.contains_key(&addr) {
            return None;
        }
        let id = self.allocate_peer_id()?;

        let mtu = connect.mtu.clamp(MINIMUM_MTU, MAXIMUM_MTU).min(SERVER_MTU);
        let window_size = connect
            .window_size
            .clamp(MINIMUM_WINDOW_SIZE, MAXIMUM_WINDOW_SIZE);
        // `enet_protocol_handle_connect`: the two session IDs both start at
        // 0xFF on the fresh peer, so a vanilla CONNECT (0xFF/0xFF) yields 0/0.
        let server_outgoing_session = ((if connect.incoming_session_id == 0xFF {
            0xFFu16
        } else {
            connect.incoming_session_id as u16
        } + 1)
            & (HEADER_SESSION_MASK >> HEADER_SESSION_SHIFT))
            as u8;
        let server_incoming_session = ((if connect.outgoing_session_id == 0xFF {
            0xFFu16
        } else {
            connect.outgoing_session_id as u16
        } + 1)
            & (HEADER_SESSION_MASK >> HEADER_SESSION_SHIFT))
            as u8;

        let channel_count = connect.channel_count as usize;
        let mut peer = Peer {
            id,
            addr,
            client_peer_id: connect.outgoing_peer_id & MAXIMUM_PEER_ID,
            incoming_session_id: server_incoming_session as u16,
            outgoing_session_id: server_outgoing_session as u16,
            mtu,
            state: PeerState::AcknowledgingConnect,
            channels: (0..channel_count).map(|_| Channel::default()).collect(),
            control_queue: VecDeque::new(),
            sent_reliable: Vec::new(),
            acknowledgements: VecDeque::new(),
            next_control_sequence: 0,
            round_trip_time: DEFAULT_RTO_MS,
            round_trip_variance: 0,
            last_receive_time: now_ms,
            compression: true,
            round_robin_channel: 0,
        };

        let verify = VerifyConnect {
            outgoing_peer_id: id,
            incoming_session_id: server_outgoing_session,
            outgoing_session_id: server_incoming_session,
            mtu,
            window_size,
            channel_count: connect.channel_count,
            incoming_bandwidth: 0,
            outgoing_bandwidth: 0,
            packet_throttle_interval: connect.packet_throttle_interval,
            packet_throttle_acceleration: connect.packet_throttle_acceleration,
            packet_throttle_deceleration: connect.packet_throttle_deceleration,
            connect_id: connect.connect_id,
        };
        let sequence = peer.next_control_sequence();
        peer.control_queue.push_back(Outgoing {
            command: Command::VerifyConnect {
                header: CommandHeader {
                    command: CommandNumber::VerifyConnect as u8 | COMMAND_FLAG_ACKNOWLEDGE,
                    channel_id: 0xFF,
                    reliable_sequence_number: sequence,
                },
                verify,
            },
            payload: Vec::new(),
            reliable: true,
        });
        peer.state = PeerState::Connected;

        self.addr_to_peer.insert(addr, id);
        self.peers.insert(id, peer);
        events.push(ServerEvent::Connected { peer: id, addr });
        Some(id)
    }

    fn remove_peer(&mut self, peer: u16, events: &mut Vec<ServerEvent>) {
        if let Some(peer) = self.peers.remove(&peer) {
            self.addr_to_peer.remove(&peer.addr);
            events.push(ServerEvent::Disconnected { peer: peer.id });
        }
    }

    fn check_timeouts(&mut self, now_ms: u64, events: &mut Vec<ServerEvent>) {
        let mut expired = Vec::new();
        for (&id, peer) in self.peers.iter_mut() {
            if now_ms.saturating_sub(peer.last_receive_time) >= DEFAULT_TIMEOUT_MS {
                expired.push(id);
                continue;
            }
            let mut timed_out = false;
            for sent in &mut peer.sent_reliable {
                if now_ms < sent.sent_time.saturating_add(sent.rto) {
                    continue;
                }
                let elapsed = now_ms.saturating_sub(sent.first_sent_time);
                if elapsed >= DEFAULT_TIMEOUT_MS || sent.attempts >= 10 {
                    timed_out = true;
                    break;
                }
                sent.rto = sent.rto.saturating_mul(2).min(60_000);
                sent.sent_time = now_ms;
                sent.attempts += 1;
                sent.needs_retransmit = true;
            }
            if timed_out {
                expired.push(id);
            }
        }
        for id in expired {
            self.remove_peer(id, events);
        }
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
                .decompressor
                .decompress(&data[header_size..], 64 * 1024);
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

    fn process_peer_command(
        &mut self,
        peer_id: u16,
        command: Command,
        payload: &[u8],
        now_ms: u64,
        events: &mut Vec<ServerEvent>,
        disconnect_peer: &mut bool,
    ) -> bool {
        let Some(peer) = self.peers.get_mut(&peer_id) else {
            return false;
        };
        let connected = peer.state == PeerState::Connected;
        match command {
            Command::Acknowledge {
                header,
                received_reliable_sequence_number,
                ..
            } => {
                let index = peer.sent_reliable.iter().position(|sent| {
                    sent.channel == header.channel_id
                        && sent.sequence == received_reliable_sequence_number
                });
                if let Some(index) = index {
                    let sent = peer.sent_reliable.remove(index);
                    let rtt = now_ms.saturating_sub(sent.sent_time).max(1);
                    peer.update_round_trip_time(rtt);
                    peer.last_receive_time = now_ms;
                    if matches!(sent.command, Command::Disconnect { .. })
                        && peer.state == PeerState::Disconnecting
                    {
                        *disconnect_peer = true;
                    }
                    if matches!(sent.command, Command::VerifyConnect { .. })
                        && peer.state == PeerState::AcknowledgingConnect
                    {
                        peer.state = PeerState::Connected;
                    }
                }
                true
            }
            Command::VerifyConnect { .. } | Command::Connect { .. } => false,
            Command::Disconnect { .. } => {
                *disconnect_peer = true;
                true
            }
            Command::Ping { .. } => connected,
            Command::SendReliable {
                header,
                data_length,
            } => {
                let accepted = connected
                    && payload.len() == data_length as usize
                    && (header.channel_id as usize) < peer.channels.len();
                if accepted {
                    let channel = peer.channels.get_mut(header.channel_id as usize).unwrap();
                    receive_reliable(
                        peer_id,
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
                let accepted = connected
                    && payload.len() == data_length as usize
                    && (header.channel_id as usize) < peer.channels.len();
                if accepted {
                    let channel = peer.channels.get_mut(header.channel_id as usize).unwrap();
                    receive_unreliable(
                        peer_id,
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
                let accepted = connected
                    && payload.len() == data_length as usize
                    && (header.channel_id as usize) < peer.channels.len();
                if accepted {
                    events.push(ServerEvent::Receive {
                        peer: peer_id,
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
                let accepted = connected
                    && payload.len() == data_length as usize
                    && (header.channel_id as usize) < peer.channels.len();
                if accepted {
                    let channel = peer.channels.get_mut(header.channel_id as usize).unwrap();
                    receive_fragment(
                        peer_id,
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
            Command::BandwidthLimit { .. } | Command::ThrottleConfigure { .. } => connected,
        }
    }
}

fn encode_peer_datagram(
    peer: &Peer,
    now_ms: u64,
    commands: Vec<DatagramCommand>,
    compressor: &mut RangeCoder,
) -> Vec<u8> {
    let mut body = Vec::new();
    for item in &commands {
        body.extend_from_slice(&item.command.write());
        body.extend_from_slice(&item.payload);
    }

    let mut header = ProtocolHeader {
        peer_id: peer.client_peer_id,
        session_id: peer.outgoing_session_id & (HEADER_SESSION_MASK >> HEADER_SESSION_SHIFT),
        sent_time: Some(now_ms as u16),
        compressed: false,
    };

    if peer.compression && !body.is_empty() {
        let compressed = compressor.compress_with_limit(&body, body.len());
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

fn receive_reliable(
    peer_id: u16,
    channel_id: u8,
    channel: &mut Channel,
    sequence: u16,
    payload: Vec<u8>,
    events: &mut Vec<ServerEvent>,
) {
    if !sequence_is_newer(sequence, channel.incoming_reliable_seq) {
        return;
    }
    if sequence.wrapping_sub(channel.incoming_reliable_seq) as usize > RELIABLE_WINDOW_SIZE {
        return;
    }
    channel.pending_reliable.insert(sequence, payload);
    drain_reliable(peer_id, channel_id, channel, events);
}

#[allow(clippy::too_many_arguments)]
fn receive_fragment(
    peer_id: u16,
    channel_id: u8,
    channel: &mut Channel,
    start_sequence_number: u16,
    fragment_count: u32,
    fragment_number: u32,
    total_length: u32,
    fragment_offset: u32,
    payload: &[u8],
    events: &mut Vec<ServerEvent>,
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

    drain_reliable(peer_id, channel_id, channel, events);
}

fn receive_unreliable(
    peer_id: u16,
    channel_id: u8,
    channel: &mut Channel,
    reliable_sequence: u16,
    unreliable_sequence: u16,
    payload: Vec<u8>,
    events: &mut Vec<ServerEvent>,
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
    events.push(ServerEvent::Receive {
        peer: peer_id,
        channel: channel_id,
        data: payload,
    });
    drain_unreliable(peer_id, channel_id, channel, events);
}

fn drain_reliable(
    peer_id: u16,
    channel_id: u8,
    channel: &mut Channel,
    events: &mut Vec<ServerEvent>,
) {
    loop {
        let next = channel.incoming_reliable_seq.wrapping_add(1);

        if let Some((fragment_count, data)) = channel.completed_assemblies.remove(&next) {
            channel.incoming_reliable_seq =
                next.wrapping_add(fragment_count.saturating_sub(1) as u16);
            channel.incoming_unreliable_seq = 0;
            events.push(ServerEvent::Receive {
                peer: peer_id,
                channel: channel_id,
                data,
            });
            drain_unreliable(peer_id, channel_id, channel, events);
            continue;
        }

        if let Some(data) = channel.pending_reliable.remove(&next) {
            channel.incoming_reliable_seq = next;
            channel.incoming_unreliable_seq = 0;
            events.push(ServerEvent::Receive {
                peer: peer_id,
                channel: channel_id,
                data,
            });
            drain_unreliable(peer_id, channel_id, channel, events);
            continue;
        }

        break;
    }
}

fn drain_unreliable(
    peer_id: u16,
    channel_id: u8,
    channel: &mut Channel,
    events: &mut Vec<ServerEvent>,
) {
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
        events.push(ServerEvent::Receive {
            peer: peer_id,
            channel: channel_id,
            data,
        });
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
    use crate::client::{EnetClient, Event};
    use crate::protocol::{Connect, Datagram, MAXIMUM_WINDOW_SIZE};
    use std::net::Ipv4Addr;

    fn connect_datagram(connect: Connect) -> Vec<u8> {
        Datagram {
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
                        channel_id: 0xFF,
                        reliable_sequence_number: 1,
                    },
                    connect,
                },
                payload: Vec::new(),
            }],
        }
        .write(0)
    }

    fn default_connect() -> Connect {
        Connect {
            outgoing_peer_id: 0,
            incoming_session_id: 0xFF,
            outgoing_session_id: 0xFF,
            mtu: 1400,
            window_size: MAXIMUM_WINDOW_SIZE,
            channel_count: 1,
            incoming_bandwidth: 0,
            outgoing_bandwidth: 0,
            packet_throttle_interval: 5000,
            packet_throttle_acceleration: 2,
            packet_throttle_deceleration: 2,
            connect_id: 0x1234_5678,
            data: PROTOCOL_VERSION_075,
        }
    }

    fn parse_wire(
        coder: &mut RangeCoder,
        data: &[u8],
    ) -> (ProtocolHeader, Vec<(Command, Vec<u8>)>) {
        let (header, header_size) = ProtocolHeader::parse(data).unwrap();
        let body = if header.compressed {
            coder.decompress(&data[header_size..], 64 * 1024)
        } else {
            data[header_size..].to_vec()
        };
        let mut commands = Vec::new();
        let mut position = 0usize;
        while position < body.len() {
            let (command, size) = Command::parse(&body[position..]).unwrap();
            let length = command_payload_length(&command);
            let end = position + size + length;
            commands.push((command, body[position + size..end].to_vec()));
            position = end;
        }
        (header, commands)
    }

    #[test]
    fn connect_gets_a_verify_connect() {
        let mut server = EnetServer::bind((Ipv4Addr::LOCALHOST, 0), 8).unwrap();
        let addr = "127.0.0.1:40000".parse().unwrap();
        let events = server.handle_datagram(&connect_datagram(default_connect()), addr, 10);
        assert_eq!(events, vec![ServerEvent::Connected { peer: 0, addr }]);
        assert_eq!(server.peer_count(), 1);

        let mut coder = RangeCoder::new();
        let datagrams = server.poll_transmit(10);
        assert_eq!(datagrams.len(), 1);
        let (header, commands) = parse_wire(&mut coder, &datagrams[0].1);
        // The server addresses the client by its advertised peer ID.
        assert_eq!(header.peer_id, 0);
        assert_eq!(header.session_id, 0);
        match &commands[0].0 {
            Command::VerifyConnect { verify, .. } => {
                assert_eq!(verify.outgoing_peer_id, 0);
                assert_eq!(verify.incoming_session_id, 0);
                assert_eq!(verify.outgoing_session_id, 0);
                assert_eq!(verify.connect_id, 0x1234_5678);
                assert_eq!(verify.mtu, 1400);
                assert_eq!(verify.channel_count, 1);
                assert_eq!(verify.packet_throttle_interval, 5000);
            }
            other => panic!("expected VERIFY_CONNECT, got {other:?}"),
        }

        // A second client gets a different peer ID and session.
        let addr2: SocketAddr = "127.0.0.1:40001".parse().unwrap();
        let mut connect = default_connect();
        connect.connect_id = 0xdead_beef;
        let events = server.handle_datagram(&connect_datagram(connect), addr2, 20);
        assert_eq!(
            events,
            vec![ServerEvent::Connected {
                peer: 1,
                addr: addr2
            }]
        );
        let datagrams = server.poll_transmit(20);
        let (_, commands) = parse_wire(&mut coder, &datagrams[0].1);
        match &commands[0].0 {
            Command::VerifyConnect { verify, .. } => {
                assert_eq!(verify.outgoing_peer_id, 1);
                assert_eq!(verify.connect_id, 0xdead_beef);
            }
            other => panic!("expected VERIFY_CONNECT, got {other:?}"),
        }
    }

    #[test]
    fn wrong_protocol_version_is_rejected() {
        let mut server = EnetServer::bind((Ipv4Addr::LOCALHOST, 0), 8).unwrap();
        let addr = "127.0.0.1:40000".parse().unwrap();
        let mut connect = default_connect();
        connect.data = 4;
        let events = server.handle_datagram(&connect_datagram(connect), addr, 10);
        assert!(events.is_empty());
        assert_eq!(server.peer_count(), 0);
    }

    struct Loopback {
        server: EnetServer,
        socket: UdpSocket,
        client: EnetClient,
        now: u64,
    }

    impl Loopback {
        fn new() -> Self {
            let server = EnetServer::bind((Ipv4Addr::LOCALHOST, 0), 8).unwrap();
            let server_addr = server.local_addr().unwrap();
            let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            socket.connect(server_addr).unwrap();
            socket.set_nonblocking(true).unwrap();
            let client = EnetClient::new(0, 1, 1400).with_connect_data(PROTOCOL_VERSION_075);
            Self {
                server,
                socket,
                client,
                now: 0,
            }
        }

        fn pump(&mut self, steps: usize) -> (Vec<ServerEvent>, Vec<Event>) {
            let mut server_events = Vec::new();
            let mut client_events = Vec::new();
            for _ in 0..steps {
                self.now += 5;
                for datagram in self.client.poll_transmit(self.now) {
                    self.socket.send(&datagram).unwrap();
                }
                self.server.flush(self.now).unwrap();
                server_events.extend(self.server.service(self.now).unwrap());

                let mut buffer = [0u8; 65536];
                loop {
                    match self.socket.recv(&mut buffer) {
                        Ok(length) => client_events
                            .extend(self.client.handle_datagram(&buffer[..length], self.now)),
                        Err(error)
                            if error.kind() == std::io::ErrorKind::WouldBlock
                                || error.kind() == std::io::ErrorKind::TimedOut =>
                        {
                            break;
                        }
                        Err(error) => panic!("client recv failed: {error}"),
                    }
                }
                for datagram in self.client.poll_transmit(self.now) {
                    self.socket.send(&datagram).unwrap();
                }
            }
            (server_events, client_events)
        }

        fn peer(&self) -> u16 {
            self.server.peers().first().unwrap().0
        }
    }

    #[test]
    fn udp_loopback_handshake_and_reliable_payloads() {
        let mut loopback = Loopback::new();
        for datagram in loopback.client.connect() {
            loopback.socket.send(&datagram.write(0)).unwrap();
        }
        let (server_events, client_events) = loopback.pump(10);
        assert!(client_events.contains(&Event::Connected));
        assert!(
            server_events
                .iter()
                .any(|event| matches!(event, ServerEvent::Connected { .. }))
        );
        assert!(loopback.client.is_connected());
        assert_eq!(loopback.server.peer_count(), 1);
        let peer = loopback.peer();

        // Client -> server reliable payload.
        loopback.client.queue_reliable(0, b"from client").unwrap();
        let (server_events, _) = loopback.pump(4);
        assert!(server_events.iter().any(|event| matches!(
            event,
            ServerEvent::Receive { data, channel: 0, .. } if data == b"from client"
        )));

        // Server -> client reliable payload.
        loopback
            .server
            .queue_reliable(peer, 0, b"from server")
            .unwrap();
        let (_, client_events) = loopback.pump(4);
        assert!(client_events.iter().any(|event| matches!(
            event,
            Event::Packet { data, channel: 0 } if data == b"from server"
        )));

        // A highly repetitive payload is compressed by the range coder before
        // it goes on the wire.
        let repetitive = vec![b'A'; 1500];
        loopback
            .server
            .queue_reliable(peer, 0, &repetitive)
            .unwrap();
        let wires = loopback.server.poll_transmit(loopback.now);
        assert!(!wires.is_empty());
        let mut compressed = 0usize;
        for (addr, wire) in &wires {
            let (header, _) = ProtocolHeader::parse(wire).unwrap();
            if header.compressed {
                compressed += 1;
            }
            loopback.server.socket.send_to(wire, addr).unwrap();
        }
        assert!(compressed > 0, "no datagram was compressed");
        let (_, client_events) = loopback.pump(6);
        assert!(client_events.iter().any(|event| matches!(
            event,
            Event::Packet { data, channel: 0 } if *data == repetitive
        )));

        // A payload larger than the MTU exercises fragmentation and
        // reassembly.
        let large: Vec<u8> = (0..5000u32).map(|value| (value % 251) as u8).collect();
        loopback.server.queue_reliable(peer, 0, &large).unwrap();
        let (_, client_events) = loopback.pump(30);
        assert!(client_events.iter().any(|event| matches!(
            event,
            Event::Packet { data, channel: 0 } if *data == large
        )));

        // Dropping the first copy and waiting past the RTO retransmits it.
        loopback
            .server
            .queue_reliable(peer, 0, b"retry me")
            .unwrap();
        let first = loopback.server.poll_transmit(loopback.now);
        assert!(!first.is_empty());
        // The RTT estimate has grown while the previous bursts were pumped,
        // so wait well past it (its RTO is doubled on the first timeout).
        loopback.now += 5_000;
        let _ = loopback.server.service(loopback.now).unwrap();
        let retransmit = loopback.server.poll_transmit(loopback.now);
        assert!(
            !retransmit.is_empty(),
            "no retransmission after the RTO elapsed"
        );
        for (addr, wire) in retransmit {
            loopback.server.socket.send_to(&wire, addr).unwrap();
        }
        let (_, client_events) = loopback.pump(4);
        assert!(client_events.iter().any(|event| matches!(
            event,
            Event::Packet { data, channel: 0 } if data == b"retry me"
        )));

        // A client-initiated DISCONNECT is acknowledged and the peer dropped.
        loopback.client.disconnect();
        let (server_events, client_events) = loopback.pump(8);
        assert!(server_events.iter().any(|event| matches!(
            event,
            ServerEvent::Disconnected { peer: p } if *p == peer
        )));
        assert!(client_events.contains(&Event::Disconnected));
        assert_eq!(loopback.server.peer_count(), 0);
    }
}
