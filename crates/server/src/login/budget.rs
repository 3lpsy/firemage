use crate::error::{Error, Result};
use axum::http::StatusCode;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const WINDOW: Duration = Duration::from_secs(60);
// Server-wide backstop shared by every unauthenticated login-adjacent route.
pub(crate) const GLOBAL_LIMIT: u32 = 300;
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

// Rate limits for unauthenticated login routes: one global window as a backstop plus a
// bounded per-username window, so a flood against one name cannot lock out everyone.
pub(crate) struct LoginBudget {
    global: Window,
    users: HashMap<String, Window>,
}
impl LoginBudget {
    pub(crate) fn new() -> Self {
        Self {
            global: Window::new(Instant::now()),
            users: HashMap::new(),
        }
    }
    // Spends one request from the global window.
    pub(crate) fn charge_global(&mut self) -> Result<()> {
        self.charge_global_at(Instant::now())
    }
    // Spends one global request and one for `username`. The 429 is identical for known and
    // unknown names, so it never reveals whether an account exists.
    pub(crate) fn charge_password(&mut self, username: &str) -> Result<()> {
        self.charge_password_at(username, Instant::now())
    }
    pub(super) fn charge_global_at(&mut self, now: Instant) -> Result<()> {
        let allowed = self.global.charge(now, GLOBAL_LIMIT);
        if !allowed && self.global.is_first_refusal() {
            tracing::warn!(scope = "global", "login rate limited");
        }
        ensure_allowed(allowed)
    }
    pub(super) fn charge_password_at(&mut self, username: &str, now: Instant) -> Result<()> {
        self.charge_global_at(now)?;
        self.charge_user_at(username, now)
    }
    pub(super) fn charge_user_at(&mut self, username: &str, now: Instant) -> Result<()> {
        if !self.users.contains_key(username) && self.users.len() >= USER_KEYS {
            self.evict_oldest(now);
        }
        let window = self
            .users
            .entry(username.to_owned())
            .or_insert_with(|| Window::new(now));
        let allowed = window.charge(now, USER_LIMIT);
        if !allowed && window.is_first_refusal() {
            tracing::warn!(scope = "user", "login rate limited");
        }
        ensure_allowed(allowed)
    }
    #[cfg(test)]
    pub(super) fn is_tracking(&self, username: &str) -> bool {
        self.users.contains_key(username)
    }
    #[cfg(test)]
    pub(super) fn user_count(&self) -> usize {
        self.users.len()
    }
    // Drops expired windows, then the stalest one if the map is still full.
    fn evict_oldest(&mut self, now: Instant) {
        self.users
            .retain(|_, window| now.duration_since(window.started) < WINDOW);
        if self.users.len() >= USER_KEYS
            && let Some(name) = self
                .users
                .iter()
                .min_by_key(|(_, window)| window.started)
                .map(|(name, _)| name.clone())
        {
            self.users.remove(&name);
        }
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
