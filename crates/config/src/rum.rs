use serde::{Deserialize, Serialize};

/// Browser RUM for the web UI, off by default and host-managed. A signed-in page receives these values with its
/// session; `client_token` is public to every signed-in viewer, so it is a RUM-only token or a relay's placeholder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rum {
    pub enabled: bool,
    pub organization: String,
    pub client_token: String,
    /// Host with an optional port; empty means the page's own origin.
    pub site: String,
    pub service: String,
    pub env: String,
    pub session_sample_rate: u32,
}
impl Default for Rum {
    fn default() -> Self {
        Self {
            enabled: false,
            organization: String::new(),
            client_token: String::new(),
            site: String::new(),
            service: "firemage".into(),
            env: "production".into(),
            session_sample_rate: 100,
        }
    }
}
impl Rum {
    /// Refuse a malformed value by name. Only shape is checked, and only while RUM is on.
    pub fn validate(&self) -> anyhow::Result<()> {
        if !self.enabled {
            return Ok(());
        }
        firemage_errors::ensure_valid!(
            is_token(&self.organization, 64),
            "rum.organization must be 1-64 of A-Z, a-z, 0-9, _ and -"
        );
        firemage_errors::ensure_valid!(
            is_token(&self.client_token, 128),
            "rum.client_token must be 1-128 of A-Z, a-z, 0-9, _ and -"
        );
        firemage_errors::ensure_valid!(
            self.site.is_empty() || is_site(&self.site),
            "rum.site must be a host with an optional port, without scheme or path"
        );
        firemage_errors::ensure_valid!(
            is_name(&self.service),
            "rum.service must be 1-64 of a-z, 0-9, ., _ and -, starting alphanumeric"
        );
        firemage_errors::ensure_valid!(
            is_name(&self.env),
            "rum.env must be 1-64 of a-z, 0-9, ., _ and -, starting alphanumeric"
        );
        firemage_errors::ensure_valid!(
            self.session_sample_rate <= 100,
            "rum.session_sample_rate must be an integer from 0 to 100"
        );
        Ok(())
    }
    /// The origin the CSP's `connect-src` must add: none while off, or while the page posts to its own origin.
    pub fn connect_origin(&self) -> Option<String> {
        (self.enabled && !self.site.is_empty()).then(|| format!("https://{}", self.site))
    }
}
/// The startup line, which never names the token.
impl std::fmt::Display for Rum {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if !self.enabled {
            return write!(f, "rum: off");
        }
        let site = if self.site.is_empty() {
            "self"
        } else {
            &self.site
        };
        write!(
            f,
            "rum: on, site {site}, organization {}",
            self.organization
        )
    }
}
impl crate::Server {
    pub fn rum(&self) -> Rum {
        self.rum.clone().unwrap_or_default()
    }
}

fn is_token(value: &str, max: usize) -> bool {
    (1..=max).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_name(value: &str) -> bool {
    let mut bytes = value.bytes();
    value.len() <= 64
        && bytes
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
}

fn is_site(value: &str) -> bool {
    let (host, port) = match value.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (value, None),
    };
    let port_ok = port.is_none_or(|p| {
        (1..=5).contains(&p.len())
            && p.bytes().all(|b| b.is_ascii_digit())
            && p.parse::<u32>().is_ok_and(|n| (1..=65535).contains(&n))
    });
    let label_ok = |label: &str| {
        (1..=63).contains(&label.len())
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    value.len() <= 255 && port_ok && host.split('.').all(label_ok)
}
