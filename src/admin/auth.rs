//! The admin key, the per-IP failure limiter and upload tickets.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use hmac::{Hmac, KeyInit as _, Mac as _};
use sha2::Sha256;
use subtle::ConstantTimeEq as _;

use crate::error::{Error, Result};
use crate::library::check_game;

/// The shortest admin key accepted, in characters.
pub const MIN_KEY_LEN: usize = 32;

/// The admin API's shared secret, at least [`MIN_KEY_LEN`] characters.
///
/// Its `Debug` output hides the value, so it never reaches a log.
#[derive(Clone)]
pub struct AdminKey(String);

impl std::fmt::Debug for AdminKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AdminKey(..)")
    }
}

impl AdminKey {
    /// Wraps `key`, refusing one shorter than [`MIN_KEY_LEN`] characters.
    ///
    /// ```
    /// use gamefetch::admin::AdminKey;
    ///
    /// assert!(AdminKey::new("short".into()).is_err());
    /// assert!(AdminKey::new("k".repeat(32)).is_ok());
    /// ```
    pub fn new(key: String) -> Result<Self> {
        if key.chars().count() < MIN_KEY_LEN {
            return Err(Error::AdminKeyTooShort(MIN_KEY_LEN));
        }
        Ok(Self(key))
    }

    /// A fresh key: 64 lowercase hex characters from 32 random bytes.
    pub fn generate() -> Result<Self> {
        let mut raw = [0u8; 32];
        getrandom::fill(&mut raw).map_err(Error::Random)?;
        Ok(Self(hex::encode(raw)))
    }

    /// The key itself, to print or send; never log it.
    pub fn reveal(&self) -> &str {
        &self.0
    }

    /// Whether `given` is the key, compared in constant time.
    pub(crate) fn matches(&self, given: &str) -> bool {
        self.0.as_bytes().ct_eq(given.as_bytes()).into()
    }

    fn mac(&self, msg: &str) -> Hmac<Sha256> {
        #[expect(clippy::expect_used, reason = "HMAC takes keys of any length")]
        let mut mac = Hmac::<Sha256>::new_from_slice(self.0.as_bytes()).expect("any key length");
        mac.update(msg.as_bytes());
        mac
    }
}

/// What an upload ticket grants: one upload of one game version, until `expiry`.
///
/// The text form is
/// `v1:<upload>:<game>:<hex(version)>:<expiry>:<hex(mac)>`, where `mac` is
/// HMAC-SHA256 keyed with the admin key over `upload|game|version|expiry`.
///
/// ```
/// use gamefetch::admin::{AdminKey, Ticket};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let key = AdminKey::new("k".repeat(32))?;
/// let ticket = Ticket {
///     upload: "0123456789abcdef0123456789abcdef".into(),
///     game: "repo".into(),
///     version: "2026-12-09".into(),
///     expiry: 2_000_000_000,
/// };
/// let text = ticket.sign(&key);
/// assert_eq!(Ticket::verify(&text, &key, 1_900_000_000), Some(ticket));
/// assert_eq!(Ticket::verify(&text, &key, 2_100_000_000), None);
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticket {
    /// The upload id: 32 lowercase hex characters.
    pub upload: String,
    /// The game id, valid for [`check_game`].
    pub game: String,
    /// The version label: 1 to 64 characters from `[A-Za-z0-9._-]`.
    pub version: String,
    /// When it stops working, in Unix seconds.
    pub expiry: u64,
}

impl Ticket {
    fn message(&self) -> String {
        format!(
            "{}|{}|{}|{}",
            self.upload, self.game, self.version, self.expiry
        )
    }

    /// The signed text form, as the server issues it.
    pub fn sign(&self, key: &AdminKey) -> String {
        let mac = key.mac(&self.message()).finalize().into_bytes();
        format!(
            "v1:{}:{}:{}:{}:{}",
            self.upload,
            self.game,
            hex::encode(self.version.as_bytes()),
            self.expiry,
            hex::encode(mac)
        )
    }

    /// The ticket in `text` if it is well formed, signed with `key` and not
    /// expired at `now` (Unix seconds).
    pub fn verify(text: &str, key: &AdminKey, now: u64) -> Option<Self> {
        let mut parts = text.strip_prefix("v1:")?.split(':');
        let (upload, game, version, expiry, mac) = (
            parts.next()?,
            parts.next()?,
            parts.next()?,
            parts.next()?,
            parts.next()?,
        );
        if parts.next().is_some()
            || !is_upload_id(upload)
            || check_game(game).is_err()
            || expiry.is_empty()
            || !expiry.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let version = String::from_utf8(hex::decode(version).ok()?).ok()?;
        if !is_version(&version) {
            return None;
        }
        let ticket = Self {
            upload: upload.to_string(),
            game: game.to_string(),
            version,
            expiry: expiry.parse().ok()?,
        };
        // Sign the expiry as sent, so a leading zero cannot alias another ticket.
        let msg = format!(
            "{}|{}|{}|{}",
            ticket.upload, ticket.game, ticket.version, expiry
        );
        key.mac(&msg).verify_slice(&hex::decode(mac).ok()?).ok()?;
        (now <= ticket.expiry).then_some(ticket)
    }
}

/// An upload id: 32 lowercase hex characters.
pub(crate) fn is_upload_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A version label: 1 to 64 characters from `[A-Za-z0-9._-]`.
pub(crate) fn is_version(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// Failures allowed per IP within [`WINDOW`].
const MAX_FAILURES: u32 = 10;
/// How long failures are counted, and how long an IP is then refused.
const WINDOW: Duration = Duration::from_secs(60);
/// IPs tracked before stale entries are pruned.
const PRUNE_AT: usize = 1024;

/// Counts failed admin key attempts per IP.
#[derive(Debug, Default)]
pub(crate) struct Limiter {
    ips: Mutex<HashMap<IpAddr, Failures>>,
}

#[derive(Debug, Clone, Copy)]
struct Failures {
    since: Instant,
    count: u32,
    blocked_until: Option<Instant>,
}

impl Limiter {
    /// Whether `ip` is refused right now.
    pub(crate) fn blocked(&self, ip: IpAddr) -> bool {
        let ips = self.ips.lock().unwrap_or_else(PoisonError::into_inner);
        ips.get(&ip)
            .and_then(|f| f.blocked_until)
            .is_some_and(|until| Instant::now() < until)
    }

    /// Records a failure; the tenth within [`WINDOW`] blocks `ip` for [`WINDOW`].
    pub(crate) fn fail(&self, ip: IpAddr) {
        let now = Instant::now();
        let mut ips = self.ips.lock().unwrap_or_else(PoisonError::into_inner);
        if ips.len() >= PRUNE_AT {
            ips.retain(|_, f| {
                now.duration_since(f.since) < WINDOW
                    || f.blocked_until.is_some_and(|until| now < until)
            });
        }
        let f = ips.entry(ip).or_insert(Failures {
            since: now,
            count: 0,
            blocked_until: None,
        });
        if now.duration_since(f.since) >= WINDOW {
            *f = Failures {
                since: now,
                count: 0,
                blocked_until: None,
            };
        }
        f.count += 1;
        if f.count >= MAX_FAILURES {
            f.blocked_until = Some(now + WINDOW);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> AdminKey {
        AdminKey::new("0123456789abcdef0123456789abcdef".into()).unwrap()
    }

    fn ticket() -> Ticket {
        Ticket {
            upload: "0123456789abcdef0123456789abcdef".into(),
            game: "repo".into(),
            version: "v1.0_rc-2".into(),
            expiry: 1000,
        }
    }

    #[test]
    fn keys_compare_and_hide() {
        let key = key();
        assert!(key.matches("0123456789abcdef0123456789abcdef"));
        assert!(!key.matches("0123456789abcdef0123456789abcdeX"));
        assert!(!key.matches(""));
        assert_eq!(format!("{key:?}"), "AdminKey(..)");
        assert!(matches!(
            AdminKey::new("x".repeat(31)),
            Err(Error::AdminKeyTooShort(32))
        ));
        let fresh = AdminKey::generate().unwrap();
        assert_eq!(fresh.reveal().len(), 64);
        assert!(fresh.reveal().bytes().all(|b| b.is_ascii_hexdigit()));
    }

    #[test]
    fn tickets_verify_only_untouched_and_unexpired() {
        let text = ticket().sign(&key());
        assert!(text.starts_with("v1:0123456789abcdef0123456789abcdef:repo:"));
        assert_eq!(Ticket::verify(&text, &key(), 1000), Some(ticket()));
        assert_eq!(Ticket::verify(&text, &key(), 1001), None);
        let other = AdminKey::new("z".repeat(32)).unwrap();
        assert_eq!(Ticket::verify(&text, &other, 0), None);
        let tampered = text.replace(":1000:", ":9000:");
        assert_eq!(Ticket::verify(&tampered, &key(), 0), None);
        let padded = text.replace(":1000:", ":01000:");
        assert_eq!(Ticket::verify(&padded, &key(), 0), None);
        assert_eq!(Ticket::verify(&format!("{text}:x"), &key(), 0), None);
        assert_eq!(Ticket::verify("v1:", &key(), 0), None);
    }

    #[test]
    fn labels() {
        assert!(is_version("2026-12-09") && is_version(&"a".repeat(64)));
        assert!(!is_version("") && !is_version(&"a".repeat(65)) && !is_version("a/b"));
        assert!(!is_upload_id("0123456789ABCDEF0123456789abcdef"));
    }

    #[test]
    fn limiter_blocks_after_ten_failures() {
        let limiter = Limiter::default();
        let ip: IpAddr = [10, 0, 0, 1].into();
        for _ in 0..9 {
            limiter.fail(ip);
        }
        assert!(!limiter.blocked(ip));
        limiter.fail(ip);
        assert!(limiter.blocked(ip));
        assert!(!limiter.blocked([10, 0, 0, 2].into()));
    }
}
