//! Destinations a sandboxed command may never reach, whatever any allowlist says (PLAN.md §19.3).
//!
//! Private, loopback, link-local and cloud-metadata addresses are blocked both as literals and as the result of
//! resolving a name, so a public-looking host name that points at `10.0.0.5` (or at `169.254.169.254`) is refused.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Why an address is blocked, or `None` when it is an ordinary public address.
pub fn blocked_ip(ip: IpAddr) -> Option<&'static str> {
    match ip {
        IpAddr::V4(ip) => blocked_v4(ip),
        IpAddr::V6(ip) => blocked_v6(ip),
    }
}

fn blocked_v4(ip: Ipv4Addr) -> Option<&'static str> {
    let [a, b, c, _] = ip.octets();
    if ip == Ipv4Addr::new(169, 254, 169, 254) {
        return Some("cloud metadata endpoint");
    }
    if a == 0 {
        return Some("unspecified address");
    }
    if a == 127 {
        return Some("loopback address");
    }
    if a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168) {
        return Some("private network address");
    }
    if a == 169 && b == 254 {
        return Some("link-local address");
    }
    // 100.64.0.0/10 is carrier-grade NAT; Alibaba's metadata endpoint (100.100.100.200) lives in it.
    if a == 100 && (64..=127).contains(&b) {
        return Some("shared (carrier-grade NAT) address");
    }
    // 192.0.0.0/24 holds Oracle's metadata endpoint (192.0.0.192); 198.18.0.0/15 is benchmarking.
    if (a == 192 && b == 0 && c == 0) || (a == 198 && (b == 18 || b == 19)) {
        return Some("reserved address");
    }
    if a >= 224 {
        return Some("multicast or reserved address");
    }
    None
}

fn blocked_v6(ip: Ipv6Addr) -> Option<&'static str> {
    if ip.is_unspecified() {
        return Some("unspecified address");
    }
    if ip.is_loopback() {
        return Some("loopback address");
    }
    // ::ffff:a.b.c.d and the deprecated ::a.b.c.d forms carry an IPv4 address.
    if let Some(v4) = ip.to_ipv4() {
        return blocked_v4(v4).or(Some("IPv4-embedded address"));
    }
    let seg = ip.segments();
    // NAT64 64:ff9b::/96 and 6to4 2002::/16 embed an IPv4 destination.
    if seg[0] == 0x0064 && seg[1] == 0xff9b && seg[2..6].iter().all(|s| *s == 0) {
        let v4 = Ipv4Addr::new((seg[6] >> 8) as u8, seg[6] as u8, (seg[7] >> 8) as u8, seg[7] as u8);
        return blocked_v4(v4);
    }
    if seg[0] == 0x2002 {
        let v4 = Ipv4Addr::new((seg[1] >> 8) as u8, seg[1] as u8, (seg[2] >> 8) as u8, seg[2] as u8);
        return blocked_v4(v4);
    }
    if seg[0] & 0xfe00 == 0xfc00 {
        // Includes AWS's fd00:ec2::254.
        return Some("unique-local address");
    }
    if seg[0] & 0xffc0 == 0xfe80 {
        return Some("link-local address");
    }
    if seg[0] & 0xffc0 == 0xfec0 {
        return Some("site-local address");
    }
    if seg[0] & 0xff00 == 0xff00 {
        return Some("multicast address");
    }
    None
}

/// Lowercase, strip the root label's dot and the brackets of an IPv6 literal.
pub fn normalize_host(host: &str) -> String {
    let host = host.trim();
    let host = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(host);
    host.trim_end_matches('.').to_ascii_lowercase()
}

/// Why a host name or address literal is blocked without resolving it, or `None`.
///
/// Covers IP literals (including the sloppy `127.1`, `2130706433` and `0x7f.1` spellings that resolvers accept),
/// `localhost`, the internal-only suffixes (`.internal`, `.local`, ...) and single-label names. Names that resolve
/// to a blocked address are caught by the policy engine's resolver check.
pub fn blocked_host(host: &str) -> Option<&'static str> {
    let host = normalize_host(host);
    if host.is_empty() {
        return Some("empty host");
    }
    let literal = host.split('%').next().unwrap_or(&host);
    if let Ok(ip) = literal.parse::<IpAddr>() {
        return blocked_ip(ip);
    }
    if looks_numeric(&host) {
        return match lenient_ipv4(&host) {
            Some(ip) => blocked_ip(IpAddr::V4(ip)).or(Some("numeric address spelling")),
            None => Some("malformed numeric address"),
        };
    }
    if host == "localhost" || host.ends_with(".localhost") {
        return Some("localhost");
    }
    for suffix in [
        ".internal",
        ".local",
        ".localdomain",
        ".home.arpa",
        ".lan",
        ".intranet",
        ".corp",
    ] {
        if host.ends_with(suffix) {
            return Some("internal-only name");
        }
    }
    if !host.contains('.') && !host.contains(':') {
        return Some("single-label name");
    }
    None
}

/// True when the host is an IPv4/IPv6 literal in the strict, canonical form.
pub fn is_ip_literal(host: &str) -> bool {
    let host = normalize_host(host);
    host.parse::<IpAddr>().is_ok()
}

/// Every dot-separated label is a decimal or `0x` hex number (so a resolver may read the whole as an IPv4 address).
fn looks_numeric(host: &str) -> bool {
    !host.is_empty()
        && host.split('.').all(|label| {
            !label.is_empty()
                && (label.bytes().all(|b| b.is_ascii_digit())
                    || label
                        .strip_prefix("0x")
                        .is_some_and(|hex| !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit())))
        })
}

/// `inet_aton`: 1 to 4 parts, each decimal, `0x` hex or leading-zero octal; the last part fills the remaining bytes.
fn lenient_ipv4(host: &str) -> Option<Ipv4Addr> {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    let mut numbers = Vec::with_capacity(parts.len());
    for part in &parts {
        let value = if let Some(hex) = part.strip_prefix("0x") {
            u64::from_str_radix(hex, 16).ok()?
        } else if part.len() > 1 && part.starts_with('0') {
            u64::from_str_radix(&part[1..], 8).ok()?
        } else {
            part.parse::<u64>().ok()?
        };
        numbers.push(value);
    }
    let (last, init) = numbers.split_last()?;
    let mut address: u64 = 0;
    for (index, value) in init.iter().enumerate() {
        if *value > 255 {
            return None;
        }
        address |= value << (24 - 8 * index as u32);
    }
    let remaining_bits = 8 * (4 - init.len() as u32);
    if remaining_bits < 32 && *last >= (1u64 << remaining_bits) || *last > u64::from(u32::MAX) {
        return None;
    }
    address |= last;
    Some(Ipv4Addr::from(address as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_loopback_link_local_and_metadata_literals_are_blocked() {
        for host in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.1",
            "169.254.169.254",
            "169.254.1.1",
            "0.0.0.0",
            "100.100.100.200",
            "192.0.0.192",
            "224.0.0.1",
            "255.255.255.255",
            "::1",
            "::",
            "fe80::1",
            "fd00:ec2::254",
            "fc00::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "[::1]",
            "64:ff9b::7f00:1",
            "2002:0a00:0001::1",
            "fe80::1%eth0",
        ] {
            assert!(blocked_host(host).is_some(), "{host} must be blocked");
        }
    }

    #[test]
    fn ordinary_public_hosts_pass() {
        for host in [
            "crates.io",
            "static.crates.io",
            "github.com",
            "93.184.216.34",
            "172.32.0.1",
            "172.15.0.1",
            "100.63.0.1",
            "2606:4700:4700::1111",
            "EXAMPLE.com.",
        ] {
            assert_eq!(blocked_host(host), None, "{host} must pass");
        }
    }

    #[test]
    fn sloppy_numeric_spellings_are_resolved_before_judging() {
        for host in [
            "127.1",
            "2130706433",
            "0x7f.0.0.1",
            "0177.0.0.1",
            "10.1",
            "0xa9fea9fe",
            "169.254.43518",
        ] {
            assert!(blocked_host(host).is_some(), "{host} must be blocked");
        }
        // A public address in sloppy form is still refused: nobody legitimate spells hosts this way.
        assert!(blocked_host("1.1").is_some());
        assert!(blocked_host("999.1.1.1").is_some());
    }

    #[test]
    fn internal_names_and_single_labels_are_blocked() {
        for host in [
            "localhost",
            "foo.localhost",
            "metadata.google.internal",
            "printer.local",
            "router.home.arpa",
            "intranet",
            "db",
        ] {
            assert!(blocked_host(host).is_some(), "{host} must be blocked");
        }
    }

    #[test]
    fn lenient_parse_matches_inet_aton() {
        assert_eq!(lenient_ipv4("127.1"), Some(Ipv4Addr::new(127, 0, 0, 1)));
        assert_eq!(lenient_ipv4("2130706433"), Some(Ipv4Addr::new(127, 0, 0, 1)));
        assert_eq!(lenient_ipv4("1.2.3"), Some(Ipv4Addr::new(1, 2, 0, 3)));
        assert_eq!(lenient_ipv4("1.2.3.4.5"), None);
        assert_eq!(lenient_ipv4("256.1.1.1"), None);
        assert_eq!(lenient_ipv4("1.65536"), Some(Ipv4Addr::new(1, 1, 0, 0)));
        assert_eq!(lenient_ipv4("1.16777216"), None);
    }

    #[test]
    fn normalization_lowercases_and_strips_dots_and_brackets() {
        assert_eq!(normalize_host(" Example.COM. "), "example.com");
        assert_eq!(normalize_host("[::1]"), "::1");
        assert!(is_ip_literal("[::1]"));
        assert!(!is_ip_literal("example.com"));
    }
}
