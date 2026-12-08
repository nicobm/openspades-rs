//! Port of `Sources/Core/ServerAddress.*`.
//!
//! A server address is a host (name or integer) plus a port, optionally
//! prefixed with `aos://` and suffixed with `:75` / `:076` to select the
//! protocol version. The ENet address conversion returns a plain host/port
//! pair; the networking crate turns it into a UDP socket address.

use std::net::ToSocketAddrs;

use crate::error::{CoreError, CoreResult};

pub const DEFAULT_PORT: u16 = 32887;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(i32)]
pub enum ProtocolVersion {
    #[default]
    Unknown = 0,
    V075 = 3,
    V076 = 4,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnetAddress {
    /// Host in the same representation ENet uses (raw 32-bit value).
    pub host: u32,
    pub port: u16,
}

fn raise(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

#[derive(Debug, Clone)]
pub struct ServerAddress {
    address: String,
    version: ProtocolVersion,
}

impl ServerAddress {
    pub fn new(address: impl Into<String>, version: ProtocolVersion) -> Self {
        let mut address = address.into();
        let mut version = version;

        if let Some((rest, detected)) = strip_version_suffix(&address) {
            address = rest;
            version = detected;
        }

        Self { address, version }
    }

    pub fn valid(&self) -> bool {
        !self.address.is_empty()
    }

    pub fn protocol_version(&self) -> ProtocolVersion {
        self.version
    }

    /// Unsigned `atol`: parses leading decimal digits, stops at the first
    /// non-digit, and returns 0 when there are none.
    pub fn parse_integer_address(text: &str) -> u32 {
        let mut value = 0u32;
        for b in text.bytes() {
            if b.is_ascii_digit() {
                value = value.wrapping_mul(10).wrapping_add((b - b'0') as u32);
            } else {
                break;
            }
        }
        value
    }

    pub fn strip_protocol(address: &str) -> &str {
        if let Some(rest) = address.strip_prefix("aos:///") {
            rest
        } else if let Some(rest) = address.strip_prefix("aos://") {
            rest
        } else {
            address
        }
    }

    /// Port of `GetENetAddress`. Host names are resolved with the system
    /// resolver (the pure-Rust equivalent of `enet_address_set_host`).
    pub fn enet_address(&self) -> CoreResult<EnetAddress> {
        let address = Self::strip_protocol(&self.address);
        let (host_part, port) = match address.rfind(':') {
            Some(pos) => {
                let port = c_atoi(&address[pos + 1..]);
                (&address[..pos], port as u16)
            }
            None => (address, DEFAULT_PORT),
        };

        if host_part.contains('.') {
            let target = format!("{host_part}:{port}");
            let addrs = target
                .to_socket_addrs()
                .map_err(|e| raise(format!("Failed to resolve {host_part}: {e}")))?;
            for addr in addrs {
                if let std::net::SocketAddr::V4(v4) = addr {
                    return Ok(EnetAddress {
                        host: u32::from_ne_bytes(v4.ip().octets()),
                        port: v4.port(),
                    });
                }
            }
            Err(raise(format!("No IPv4 address for {host_part}")))
        } else {
            Ok(EnetAddress {
                host: Self::parse_integer_address(host_part),
                port,
            })
        }
    }

    pub fn to_string_with_protocol(&self, include_protocol: bool) -> String {
        if include_protocol {
            self.address.clone()
        } else {
            Self::strip_protocol(&self.address).to_owned()
        }
    }
}

impl std::fmt::Display for ServerAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.address)
    }
}

/// Matches the original regexes `(.*):0?\.?75` and `(.*):0?\.?76`.
fn strip_version_suffix(address: &str) -> Option<(String, ProtocolVersion)> {
    let (prefix, suffix) = address.rsplit_once(':')?;
    let version = match suffix {
        "75" | "075" | ".75" | "0.75" => ProtocolVersion::V075,
        "76" | "076" | ".76" | "0.76" => ProtocolVersion::V076,
        _ => return None,
    };
    Some((prefix.to_owned(), version))
}

fn c_atoi(text: &str) -> i64 {
    let mut value = 0i64;
    let mut sign = 1i64;
    let mut iter = text.bytes().peekable();
    while let Some(&b) = iter.peek() {
        if b == b' ' {
            iter.next();
        } else {
            break;
        }
    }
    if let Some(&b) = iter.peek() {
        if b == b'-' {
            sign = -1;
            iter.next();
        } else if b == b'+' {
            iter.next();
        }
    }
    for b in iter {
        if b.is_ascii_digit() {
            value = value.saturating_mul(10).saturating_add((b - b'0') as i64);
        } else {
            break;
        }
    }
    value * sign
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn detects_protocol_suffix() {
        let a = ServerAddress::new("aos://1.2.3.4:0.75", ProtocolVersion::Unknown);
        assert_eq!(a.protocol_version(), ProtocolVersion::V075);
        assert_eq!(a.to_string_with_protocol(true), "aos://1.2.3.4");
        let b = ServerAddress::new("aos://1.2.3.4:076", ProtocolVersion::Unknown);
        assert_eq!(b.protocol_version(), ProtocolVersion::V076);
        let c = ServerAddress::new("aos://1.2.3.4:32887", ProtocolVersion::Unknown);
        assert_eq!(c.protocol_version(), ProtocolVersion::Unknown);
    }

    #[test]
    fn strips_protocol() {
        assert_eq!(ServerAddress::strip_protocol("aos:///1.2.3.4"), "1.2.3.4");
        assert_eq!(ServerAddress::strip_protocol("aos://1.2.3.4"), "1.2.3.4");
        assert_eq!(ServerAddress::strip_protocol("1.2.3.4"), "1.2.3.4");
    }

    #[test]
    fn integer_addresses() {
        assert_eq!(ServerAddress::parse_integer_address("123abc"), 123);
        let a = ServerAddress::new("aos://167772161:32887", ProtocolVersion::Unknown);
        let addr = a.enet_address().unwrap();
        assert_eq!(addr.host, 167772161);
        assert_eq!(addr.port, 32887);
    }

    #[test]
    fn default_port() {
        let a = ServerAddress::new("aos://167772161", ProtocolVersion::Unknown);
        assert_eq!(a.enet_address().unwrap().port, DEFAULT_PORT);
    }

    #[test]
    fn resolves_ipv4_literal() {
        let a = ServerAddress::new("aos://127.0.0.1:32887", ProtocolVersion::Unknown);
        let addr = a.enet_address().unwrap();
        assert_eq!(addr.port, 32887);
        assert_eq!(Ipv4Addr::from(addr.host.to_ne_bytes()), Ipv4Addr::LOCALHOST);
    }
}
