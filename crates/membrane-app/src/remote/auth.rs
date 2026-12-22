//! Signing in to the web interface: the password hash, sessions, slowing down guesses, and
//! which addresses count as the local network.

use std::{
    collections::HashMap,
    net::IpAddr,
    num::NonZeroU32,
    time::{Duration, Instant},
};

use aws_lc_rs::{
    pbkdf2,
    rand::{SecureRandom, SystemRandom},
};

/// PBKDF2-HMAC-SHA256 rounds. About 0.1 s on a slow computer: fine once per sign-in, slow
/// for someone trying passwords from a copy of the settings file.
const ROUNDS: u32 = 300_000;
const PREFIX: &str = "pbkdf2-sha256";

/// A new salted hash of `password`, as kept in `settings.toml`.
pub fn hash_password(password: &str) -> String {
    let mut salt = [0u8; 16];
    SystemRandom::new().fill(&mut salt).expect("system random");
    let mut out = [0u8; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(ROUNDS).unwrap(),
        &salt,
        password.as_bytes(),
        &mut out,
    );
    format!("{PREFIX}${ROUNDS}${}${}", hex(&salt), hex(&out))
}

/// Whether `password` matches a hash made by `hash_password` (compared in constant time).
pub fn check_password(stored: &str, password: &str) -> bool {
    let mut parts = stored.split('$');
    let (Some(PREFIX), Some(rounds), Some(salt), Some(hash), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return false;
    };
    let (Some(rounds), Some(salt), Some(hash)) = (
        rounds.parse().ok().and_then(NonZeroU32::new),
        unhex(salt),
        unhex(hash),
    ) else {
        return false;
    };
    pbkdf2::verify(
        pbkdf2::PBKDF2_HMAC_SHA256,
        rounds,
        &salt,
        password.as_bytes(),
        &hash,
    )
    .is_ok()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// A random session token for the sign-in cookie.
pub fn new_token() -> String {
    let mut t = [0u8; 32];
    SystemRandom::new().fill(&mut t).expect("system random");
    hex(&t)
}

/// How long a browser stays signed in without opening the page.
pub const SESSION_IDLE: Duration = Duration::from_secs(30 * 24 * 3600);
/// Browsers signed in at once; the one unused the longest is signed out first.
const MAX_SESSIONS: usize = 32;

/// Signed-in browsers, by token. Kept in memory: a restart signs everyone out.
#[derive(Default)]
pub struct Sessions {
    map: HashMap<String, Instant>,
}

impl Sessions {
    pub fn add(&mut self, now: Instant) -> String {
        self.map
            .retain(|_, used| now.duration_since(*used) < SESSION_IDLE);
        if self.map.len() >= MAX_SESSIONS
            && let Some(oldest) = self
                .map
                .iter()
                .min_by_key(|(_, t)| **t)
                .map(|(k, _)| k.clone())
        {
            self.map.remove(&oldest);
        }
        let token = new_token();
        self.map.insert(token.clone(), now);
        token
    }

    /// Whether `token` is signed in; it counts as used now.
    pub fn check(&mut self, token: &str, now: Instant) -> bool {
        match self.map.get_mut(token) {
            Some(used) if now.duration_since(*used) < SESSION_IDLE => {
                *used = now;
                true
            }
            Some(_) => {
                self.map.remove(token);
                false
            }
            None => false,
        }
    }

    pub fn remove(&mut self, token: &str) {
        self.map.remove(token);
    }

    pub fn clear(&mut self) {
        self.map.clear();
    }
}

/// Wrong passwords allowed in `GUESS_WINDOW` before sign-ins are refused for the rest of it.
const MAX_GUESSES: usize = 5;
const GUESS_WINDOW: Duration = Duration::from_secs(60);

/// Recent wrong passwords, from anywhere: someone guessing from many addresses is
/// slowed down as much as from one.
#[derive(Default)]
pub struct Guesses {
    wrong: Vec<Instant>,
}

impl Guesses {
    /// Counts a try as wrong before it is looked at, so many sent at once are limited too;
    /// [`right`](Self::right) takes it back. `Err`: no more tries for this long.
    pub fn start(&mut self, now: Instant) -> Result<(), Duration> {
        self.wrong.retain(|t| now.duration_since(*t) < GUESS_WINDOW);
        if self.wrong.len() >= MAX_GUESSES {
            return Err(GUESS_WINDOW - now.duration_since(self.wrong[0]));
        }
        self.wrong.push(now);
        Ok(())
    }

    /// The try started at `now` had the right password.
    pub fn right(&mut self, now: Instant) {
        if let Some(i) = self.wrong.iter().position(|t| *t == now) {
            self.wrong.remove(i);
        }
    }
}

/// This computer, or an address that only the local network uses (private ranges,
/// link-local, IPv6 unique local).
pub fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_local(IpAddr::V4(v4));
            }
            let first = v6.segments()[0];
            v6.is_loopback()
                // fc00::/7, unique local
                || (first & 0xfe00) == 0xfc00
                // fe80::/10, link-local
                || (first & 0xffc0) == 0xfe80
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords() {
        let h = hash_password("moonforge");
        assert!(h.starts_with("pbkdf2-sha256$"));
        assert!(check_password(&h, "moonforge"));
        assert!(!check_password(&h, "Moonforge"));
        assert!(!check_password("", "moonforge"));
        assert!(!check_password("pbkdf2-sha256$0$00$00", ""));
        // Same password, new salt.
        assert_ne!(h, hash_password("moonforge"));
    }

    #[test]
    fn sessions_expire() {
        let mut s = Sessions::default();
        let t0 = Instant::now();
        let token = s.add(t0);
        assert!(s.check(&token, t0 + Duration::from_secs(10)));
        assert!(!s.check("nope", t0));
        assert!(!s.check(&token, t0 + Duration::from_secs(10) + SESSION_IDLE));
        assert!(!s.check(&token, t0));
    }

    #[test]
    fn guesses_are_limited() {
        let mut g = Guesses::default();
        let t0 = Instant::now();
        for _ in 0..MAX_GUESSES {
            assert!(g.start(t0).is_ok());
        }
        assert!(g.start(t0 + Duration::from_secs(1)).is_err());
        assert!(g.start(t0 + GUESS_WINDOW).is_ok());
        // The right password doesn't count.
        let mut g = Guesses::default();
        for _ in 0..MAX_GUESSES * 2 {
            assert!(g.start(t0).is_ok());
            g.right(t0);
        }
    }

    #[test]
    fn local_addresses() {
        for a in [
            "127.0.0.1",
            "192.168.1.20",
            "10.0.0.5",
            "172.20.1.1",
            "169.254.3.4",
            "::1",
            "fd12::1",
            "fe80::1",
            "::ffff:192.168.0.2",
        ] {
            assert!(is_local(a.parse().unwrap()), "{a}");
        }
        for a in ["8.8.8.8", "172.32.0.1", "2001:db8::1", "::ffff:1.1.1.1"] {
            assert!(!is_local(a.parse().unwrap()), "{a}");
        }
    }
}
