use crate::{HttpProxy, HttpRule, HttpScheme, RuleAction};

/// Outcome of matching one request against a proxy's rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// The first matching allow rule and its index; its headers and signing apply.
    Allow(usize),
    /// A deny rule matched (its index) or nothing allowed the request.
    Deny(Option<usize>),
}

impl HttpProxy {
    /// Deny rules win over allow rules; with no match the request is denied.
    pub fn decide(
        &self,
        scheme: HttpScheme,
        host: &str,
        port: u16,
        method: &str,
        path: &str,
    ) -> Decision {
        let matching = || {
            self.rules
                .iter()
                .enumerate()
                .filter(move |(_, rule)| rule.is_match(scheme, host, port, method, path))
        };
        if let Some((index, _)) = matching().find(|(_, rule)| rule.action == RuleAction::Deny) {
            return Decision::Deny(Some(index));
        }
        match matching().next() {
            Some((index, _)) => Decision::Allow(index),
            None => Decision::Deny(None),
        }
    }
    /// Whether any allow rule covers an HTTPS destination; requests inside the tunnel are
    /// still decided one by one, so deny rules take effect there.
    pub fn is_connect_allowed(&self, host: &str, port: u16) -> bool {
        self.rules.iter().any(|rule| {
            rule.action == RuleAction::Allow
                && rule.scheme.is_match(HttpScheme::Https)
                && rule.is_authority_match(HttpScheme::Https, host, port)
        })
    }
}

impl HttpRule {
    pub fn is_match(
        &self,
        scheme: HttpScheme,
        host: &str,
        port: u16,
        method: &str,
        path: &str,
    ) -> bool {
        self.scheme.is_match(scheme)
            && self.is_authority_match(scheme, host, port)
            && (self.methods.is_empty() || self.methods.iter().any(|m| is_glob_match(m, method)))
            && path.starts_with(&self.path_prefix)
    }
    fn is_authority_match(&self, scheme: HttpScheme, host: &str, port: u16) -> bool {
        self.port.unwrap_or(scheme.default_port()) == port && is_glob_match(&self.host, host)
    }
}

/// Case-insensitive match where `*` stands for any run of characters, dots included.
pub fn is_glob_match(pattern: &str, text: &str) -> bool {
    let pattern = pattern.as_bytes();
    let text = text.as_bytes();
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && pattern[p] == b'*' {
            star = Some((p, t));
            p += 1;
        } else if p < pattern.len() && pattern[p].eq_ignore_ascii_case(&text[t]) {
            p += 1;
            t += 1;
        } else if let Some((sp, st)) = star {
            p = sp + 1;
            t = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|b| *b == b'*')
}
