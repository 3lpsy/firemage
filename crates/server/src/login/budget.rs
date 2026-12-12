use crate::error::{Error, Result};
use axum::http::StatusCode;
use std::{
    collections::HashMap,
    hash::Hash,
    net::IpAddr,
    time::{Duration, Instant},
};

const WINDOW: Duration = Duration::from_secs(60);
// Server-wide backstop shared by every unauthenticated login-adjacent route.
pub(crate) const GLOBAL_LIMIT: u32 = 300;
// Requests per remote peer, a tenth of the backstop, so one peer cannot spend it alone.
pub(crate) const PEER_LIMIT: u32 = 30;
pub(crate) const PEER_KEYS: usize = 4096;
// Password attempts per submitted username; bounds a lockout to one account name.
pub(crate) const USER_LIMIT: u32 = 10;
pub(crate) const USER_KEYS: usize = 4096;

// A fixed window: the count resets once WINDOW has elapsed since it started.
#[derive(Clone, Copy)]
struct Window {
    started: Instant,
    count: u32,
    is_reported: bool,
}
impl Window {
    fn new(now: Instant) -> Self {
        Self {
            started: now,
            count: 0,
            is_reported: false,
        }
    }
    // True for the first refusal of this window, so a flood logs once per minute.
    fn is_first_refusal(&mut self) -> bool {
        !std::mem::replace(&mut self.is_reported, true)
    }
    // Counts one request; false once the window's limit is spent.
    fn charge(&mut self, now: Instant, limit: u32) -> bool {
        if now.duration_since(self.started) >= WINDOW {
            *self = Self::new(now);
        }
        if self.count >= limit {
            return false;
        }
        self.count += 1;
        true
    }
}

// One window per key, bounded: a new key past `capacity` evicts the stalest window.
struct Windows<K> {
    windows: HashMap<K, Window>,
    limit: u32,
    capacity: usize,
    scope: &'static str,
}
impl<K: Eq + Hash + Clone> Windows<K> {
    fn new(limit: u32, capacity: usize, scope: &'static str) -> Self {
        Self {
            windows: HashMap::new(),
            limit,
            capacity,
            scope,
        }
    }
    fn charge(&mut self, key: K, now: Instant) -> Result<()> {
        if !self.windows.contains_key(&key) && self.windows.len() >= self.capacity {
            self.evict_oldest(now);
        }
        let window = self.windows.entry(key).or_insert_with(|| Window::new(now));
        let allowed = window.charge(now, self.limit);
        if !allowed && window.is_first_refusal() {
            tracing::warn!(scope = self.scope, "login rate limited");
        }
        ensure_allowed(allowed)
    }
    // Drops expired windows, then the stalest one if the map is still full.
    fn evict_oldest(&mut self, now: Instant) {
        self.windows
            .retain(|_, window| now.duration_since(window.started) < WINDOW);
        if self.windows.len() >= self.capacity
            && let Some(key) = self
                .windows
                .iter()
                .min_by_key(|(_, window)| window.started)
                .map(|(key, _)| key.clone())
        {
            self.windows.remove(&key);
        }
    }
}

// Rate limits for unauthenticated login routes: a per-peer window in front of one global
// backstop, plus a bounded per-username window, so neither one peer nor a flood against one
// name can lock out everyone.
pub(crate) struct LoginBudget {
    global: Window,
    peers: Windows<IpAddr>,
    users: Windows<String>,
}
impl LoginBudget {
    pub(crate) fn new() -> Self {
        Self {
            global: Window::new(Instant::now()),
            peers: Windows::new(PEER_LIMIT, PEER_KEYS, "peer"),
            users: Windows::new(USER_LIMIT, USER_KEYS, "user"),
        }
    }
    // Spends one request from the peer's window, then from the global one.
    pub(crate) fn charge_global(&mut self, peer: Option<IpAddr>) -> Result<()> {
        self.charge_global_at(peer, Instant::now())
    }
    // Spends one peer, one global request and one for `username`. The 429 is identical for
    // known and unknown names, so it never reveals whether an account exists.
    pub(crate) fn charge_password(&mut self, peer: Option<IpAddr>, username: &str) -> Result<()> {
        let now = Instant::now();
        self.charge_global_at(peer, now)?;
        self.charge_user_at(username, now)
    }
    // A peer refused by its own window never reaches the global one.
    pub(super) fn charge_global_at(&mut self, peer: Option<IpAddr>, now: Instant) -> Result<()> {
        if let Some(peer) = peer {
            self.peers.charge(peer, now)?;
        }
        let allowed = self.global.charge(now, GLOBAL_LIMIT);
        if !allowed && self.global.is_first_refusal() {
            tracing::warn!(scope = "global", "login rate limited");
        }
        ensure_allowed(allowed)
    }
    pub(super) fn charge_user_at(&mut self, username: &str, now: Instant) -> Result<()> {
        self.users.charge(username.to_owned(), now)
    }
    #[cfg(test)]
    pub(super) fn is_tracking(&self, username: &str) -> bool {
        self.users.windows.contains_key(username)
    }
    #[cfg(test)]
    pub(super) fn user_count(&self) -> usize {
        self.users.windows.len()
    }
}

fn ensure_allowed(allowed: bool) -> Result<()> {
    if allowed {
        return Ok(());
    }
    Err(Error(
        StatusCode::TOO_MANY_REQUESTS,
        "login rate limit reached; retry in a minute".into(),
    ))
}
