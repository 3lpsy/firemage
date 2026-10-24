use crate::{HttpProxy, HttpRule, HttpScheme, RuleAction, SchemeMatch, is_path_prefix_match};

/// Outcome of matching one request against a proxy's rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// The first matching allow rule and its index; its headers and signing apply.
    Allow(usize),
    /// A deny rule matched (its index) or nothing allowed the request.
    Deny(Option<usize>),
}

/// One request as the rules see it.
#[derive(Clone, Copy)]
struct Probe<'a> {
    scheme: HttpScheme,
    host: &'a str,
    port: u16,
    method: &'a str,
    path: &'a str,
    client: Option<&'a str>,
}

impl HttpProxy {
    /// Deny rules win over allow rules; with no match the request is denied. `client` is the
    /// request's label; deny rules also guard the real host behind an allowed `rewrite_host`.
    /// `path` must be a `canonical_path`; deny rules compare it case-insensitively.
    pub fn decide(
        &self,
        scheme: HttpScheme,
        host: &str,
        port: u16,
        method: &str,
        path: &str,
        client: Option<&str>,
    ) -> Decision {
        let probe = Probe {
            scheme,
            host,
            port,
            method,
            path,
            client,
        };
        if let Some(index) = self.first(probe, RuleAction::Deny) {
            return Decision::Deny(Some(index));
        }
        let Some(index) = self.first(probe, RuleAction::Allow) else {
            return Decision::Deny(None);
        };
        if let Some(real) = &self.rules[index].rewrite_host
            && let Some(denied) = self.first(
                Probe {
                    host: real,
                    ..probe
                },
                RuleAction::Deny,
            )
        {
            return Decision::Deny(Some(denied));
        }
        Decision::Allow(index)
    }
    /// Whether any allow rule covers an HTTPS destination for `client`; requests inside the
    /// tunnel are still decided one by one, so deny rules take effect there.
    pub fn is_connect_allowed(&self, host: &str, port: u16, client: Option<&str>) -> bool {
        self.rules.iter().any(|rule| {
            rule.action == RuleAction::Allow
                && rule.scheme.is_match(HttpScheme::Https)
                && rule.is_client_match(client)
                && rule.is_authority_match(HttpScheme::Https, host, port)
        })
    }
    fn first(&self, probe: Probe, action: RuleAction) -> Option<usize> {
        self.rules.iter().position(|rule| {
            rule.action == action
                && rule.is_client_match(probe.client)
                && rule.is_match(
                    probe.scheme,
                    probe.host,
                    probe.port,
                    probe.method,
                    probe.path,
                )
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
            && match self.action {
                RuleAction::Deny => {
                    crate::path::is_denied_path_prefix_match(&self.path_prefix, path)
                }
                RuleAction::Allow => is_path_prefix_match(&self.path_prefix, path, false),
            }
    }
    /// Whether the rule's headers and signing may go out over `scheme`: always over HTTPS,
    /// over plain HTTP only when the rule names `scheme = "http"` itself.
    pub fn is_credential_scheme(&self, scheme: HttpScheme) -> bool {
        scheme == HttpScheme::Https
            || self.scheme == SchemeMatch::Http
            || (self.headers.is_empty() && self.signing.is_none())
    }
    fn is_authority_match(&self, scheme: HttpScheme, host: &str, port: u16) -> bool {
        self.port.unwrap_or(scheme.default_port()) == port
            && match (
                self.host.parse::<std::net::IpAddr>(),
                host.parse::<std::net::IpAddr>(),
            ) {
                (Ok(pattern), Ok(address)) => pattern.to_canonical() == address.to_canonical(),
                (Ok(_), Err(_)) => false,
                _ => is_glob_match(&self.host, &firemage_network_types::canonical_host(host)),
            }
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
