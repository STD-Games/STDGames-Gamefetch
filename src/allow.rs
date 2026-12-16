//! Who may download: the client IP addresses allowed.

use std::net::IpAddr;
use std::str::FromStr;

use crate::error::{Error, Result};

/// Addresses and networks, or everyone.
///
/// ```
/// use gamefetch::AllowedIps;
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let allowed: AllowedIps = "192.168.1.0/24 10.0.0.5".parse()?;
/// assert!(allowed.contains("192.168.1.42".parse()?));
/// assert!(!allowed.contains("10.0.0.6".parse()?));
/// assert!("*".parse::<AllowedIps>()?.contains("8.8.8.8".parse()?));
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowedIps(Rule);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Rule {
    Everyone,
    Nets(Vec<Net>),
}

/// A network; a single address has the longest prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Net {
    addr: IpAddr,
    prefix: u32,
}

impl AllowedIps {
    /// Whether `ip` is allowed; an IPv4-mapped IPv6 address counts as IPv4.
    pub fn contains(&self, ip: IpAddr) -> bool {
        match &self.0 {
            Rule::Everyone => true,
            Rule::Nets(nets) => {
                let ip = ip.to_canonical();
                nets.iter().any(|net| net.contains(ip))
            }
        }
    }
}

impl FromStr for AllowedIps {
    type Err = Error;

    /// Space-separated IPs and CIDRs; `*` among them allows everyone.
    fn from_str(s: &str) -> Result<Self> {
        let mut nets = Vec::new();
        let mut everyone = false;
        for entry in s.split_whitespace() {
            if entry == "*" {
                everyone = true;
            } else {
                nets.push(Net::parse(entry).ok_or_else(|| Error::BadAllowedIp(entry.into()))?);
            }
        }
        if everyone {
            Ok(Self(Rule::Everyone))
        } else if nets.is_empty() {
            Err(Error::NoAllowedIp)
        } else {
            Ok(Self(Rule::Nets(nets)))
        }
    }
}

impl Net {
    /// `None` for anything but an IP or a CIDR without host bits, as sshd
    /// reads them too (Gamefs takes the same list).
    fn parse(entry: &str) -> Option<Self> {
        let (addr, prefix) = match entry.split_once('/') {
            Some((addr, prefix)) => (addr, Some(prefix.parse().ok()?)),
            None => (entry, None),
        };
        let addr: IpAddr = addr.parse().ok()?;
        let (bits, width) = bits(addr);
        let prefix = prefix.unwrap_or(width);
        let host_bits = bits & !mask(prefix, width);
        (prefix <= width && host_bits == 0).then_some(Self { addr, prefix })
    }

    fn contains(self, ip: IpAddr) -> bool {
        let ((net, width), (ip, ip_width)) = (bits(self.addr), bits(ip));
        width == ip_width && ip & mask(self.prefix, width) == net
    }
}

/// An address as a number, and its width in bits.
fn bits(ip: IpAddr) -> (u128, u32) {
    match ip {
        IpAddr::V4(ip) => (ip.to_bits().into(), 32),
        IpAddr::V6(ip) => (ip.to_bits(), 128),
    }
}

/// The network bits of a `width`-bit address.
fn mask(prefix: u32, width: u32) -> u128 {
    u128::MAX
        .checked_shl(width.saturating_sub(prefix))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allows(list: &str, ip: &str) -> bool {
        let list: AllowedIps = list.parse().unwrap();
        list.contains(ip.parse().unwrap())
    }

    #[test]
    fn addresses_and_networks_match() {
        assert!(allows("10.0.0.5", "10.0.0.5"));
        assert!(!allows("10.0.0.5", "10.0.0.4"));
        assert!(allows("10.0.0.5 192.168.0.0/23", "192.168.1.255"));
        assert!(!allows("192.168.0.0/23", "192.168.2.0"));
        assert!(allows("2001:db8::/32", "2001:db8:1::9"));
        assert!(!allows("2001:db8::/32", "2001:db9::1"));
    }

    #[test]
    fn families_do_not_mix_but_mapped_ipv4_is_ipv4() {
        assert!(allows("0.0.0.0/0", "8.8.8.8"));
        assert!(!allows("0.0.0.0/0", "2001:db8::1"));
        assert!(!allows("::/0", "8.8.8.8"));
        assert!(allows("10.0.0.0/8", "::ffff:10.1.2.3"));
    }

    #[test]
    fn everyone_is_explicit() {
        assert!(allows("10.0.0.1 *", "2001:db8::1"));
        for empty in ["", "  "] {
            assert!(matches!(
                empty.parse::<AllowedIps>(),
                Err(Error::NoAllowedIp)
            ));
        }
    }

    #[test]
    fn bad_entries_are_refused() {
        for bad in [
            "host.example.org",
            "10.0.0.5/24",
            "10.0.0.0/33",
            "10.0.0.0/",
            "10.0.0.*",
            "10.0.0.1,10.0.0.2",
        ] {
            assert!(
                matches!(bad.parse::<AllowedIps>(), Err(Error::BadAllowedIp(_))),
                "{bad}"
            );
        }
    }
}
