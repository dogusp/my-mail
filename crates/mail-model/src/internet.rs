//! Which addresses are on the public internet: one rule for everything a stranger can make my-mail
//! ask, a picture in a message as well as the mail server a domain names.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Whether `address` is on the public internet, and not on this computer or the user's own network.
///
/// A name with a public look can still lead to such an address: whoever connects because of a
/// stranger's name looks at every address it leads to, and connects to exactly those.
#[must_use]
pub fn is_public_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_public_v4(address),
        IpAddr::V6(address) => is_public_v6(address),
    }
}

fn is_public_v4(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    !(address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_multicast()
        || a == 0
        || a >= 240
        || (a == 100 && (64..128).contains(&b))
        // Protocol assignments, the old 6to4 relays and benchmarks.
        || [a, b, c] == [192, 0, 0]
        || [a, b, c] == [192, 88, 99]
        || (a == 198 && (18..20).contains(&b)))
}

/// Global unicast addresses, without 6to4 (`2002::/16`) and Teredo (`2001:0::/32`), which wrap any
/// IPv4 address; and the public IPv4 addresses as networks with only IPv6 write them (NAT64, RFC 6052).
fn is_public_v6(address: Ipv6Addr) -> bool {
    if let [0x64, 0xff9b, 0, 0, 0, 0, high, low] = address.segments() {
        let [a, b] = high.to_be_bytes();
        let [c, d] = low.to_be_bytes();
        return is_public_v4(Ipv4Addr::new(a, b, c, d));
    }
    let [first, second, ..] = address.segments();
    first & 0xe000 == 0x2000 && first != 0x2002 && (first, second) != (0x2001, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_addresses_are_told_from_public_ones() {
        for (address, public) in [
            ("93.184.215.14", true),
            ("2606:2800:21f:cb07:6820:80da:af6b:8b2c", true),
            ("2606:4700::1", true),
            ("64:ff9b::5db8:d70e", true),
            ("64:ff9b::7f00:1", false),
            ("64:ff9b::c0a8:1", false),
            ("64:ff9b:1::5db8:d70e", false),
            ("::ffff:10.0.0.1", false),
            ("::ffff:93.184.215.14", false),
            ("2002:a00:1::", false),
            ("2001:0:a00:1::", false),
            ("10.0.0.1", false),
            ("172.16.0.1", false),
            ("172.32.0.1", true),
            ("192.168.1.1", false),
            ("127.0.0.53", false),
            ("169.254.169.254", false),
            ("100.64.0.1", false),
            ("100.128.0.1", true),
            ("0.0.0.0", false),
            ("192.0.0.1", false),
            ("192.88.99.1", false),
            ("198.18.0.1", false),
            ("224.0.0.1", false),
            ("255.255.255.255", false),
            ("fd00::1", false),
            ("fe80::1", false),
            ("ff02::1", false),
            ("::", false),
            ("::1", false),
        ] {
            assert_eq!(
                is_public_address(address.parse().unwrap()),
                public,
                "{address}"
            );
        }
    }
}
