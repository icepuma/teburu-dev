//! Private and special-purpose address rules for the network policy.

use std::net::IpAddr;

/// Returns whether the default network policy blocks `address`.
///
/// Hosts that answer HTTP requests themselves can use this to check the
/// address they are about to connect to.
#[must_use]
pub fn is_private_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_special_ipv4(address),
        IpAddr::V6(address) => is_special_ipv6(address),
    }
}

pub(super) fn is_private_or_special_host(host: &str) -> bool {
    if host == "localhost" || host.ends_with(".localhost") {
        return true;
    }
    if let Some(ipv6) = parse_ipv6(host) {
        return is_special_ipv6(ipv6);
    }
    // Resolvers read a host with a numeric last label as an IPv4 address in
    // `inet_aton` notation. Block it if this reading fails.
    let last = host.rsplit('.').next().unwrap_or(host);
    is_ipv4_number(last) && parse_ipv4(host).is_none_or(is_special_ipv4)
}

fn is_special_ipv4(address: std::net::Ipv4Addr) -> bool {
    let [a, b, _, _] = address.octets();
    a == 0
        || a == 10
        || a == 127
        || (a == 100 && (b & 0xC0) == 64)
        || (a == 169 && b == 254)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 168)
        || (a == 192 && b == 0)
        || (a == 198 && (b == 18 || b == 19))
        || a >= 224
}

fn is_special_ipv6(address: std::net::Ipv6Addr) -> bool {
    let embedded =
        |high: u16, low: u16| is_special_ipv4((u32::from(high) << 16 | u32::from(low)).into());
    address.is_loopback()
        || address.is_unspecified()
        || address.is_unique_local()
        || address.is_unicast_link_local()
        || address.is_multicast()
        || match address.segments() {
            // IPv4-compatible, IPv4-mapped, IPv4-translated and NAT64.
            [0, 0, 0, 0, 0, 0 | 0xffff, high, low]
            | [0, 0, 0, 0, 0xffff, 0, high, low]
            | [0x64, 0xff9b, 0, 0, 0, 0, high, low]
            // 6to4.
            | [0x2002, high, low, ..] => embedded(high, low),
            // Local-use NAT64, Teredo and site-local.
            [0x64, 0xff9b, 1, ..] | [0x2001, 0, ..] | [0xfec0..=0xfeff, ..] => true,
            _ => false,
        }
}

fn is_ipv4_number(part: &str) -> bool {
    part.strip_prefix("0x").map_or_else(
        || !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()),
        |hex| hex.bytes().all(|byte| byte.is_ascii_hexdigit()),
    )
}

/// Parses the `inet_aton` forms: one to four decimal, octal (`0`) or
/// hexadecimal (`0x`) parts. The last part fills the remaining bytes.
fn parse_ipv4(host: &str) -> Option<std::net::Ipv4Addr> {
    let number = |part: &str| {
        if !is_ipv4_number(part) {
            return None;
        }
        match part.strip_prefix("0x") {
            Some("") => Some(0),
            Some(hex) => u32::from_str_radix(hex, 16).ok(),
            None if part.len() > 1 && part.starts_with('0') => u32::from_str_radix(part, 8).ok(),
            None => part.parse().ok(),
        }
    };
    let parts: Vec<u32> = host.split('.').map(number).collect::<Option<_>>()?;
    let (last, leading) = parts.split_last()?;
    if leading.len() > 3 {
        return None;
    }
    let mut address = 0;
    for (index, part) in leading.iter().enumerate() {
        address |= u32::from(u8::try_from(*part).ok()?) << (24 - 8 * index);
    }
    if u64::from(*last) >= 1 << (32 - 8 * leading.len()) {
        return None;
    }
    Some((address | last).into())
}

/// Returns whether the text of `host` is an IP address.
pub(super) fn is_address(host: &str) -> bool {
    parse_ipv6(host).is_some() || parse_ipv4(host).is_some()
}

fn parse_ipv6(host: &str) -> Option<std::net::Ipv6Addr> {
    if !host.contains(':') {
        return None;
    }
    host.parse::<std::net::Ipv6Addr>().ok()
}
