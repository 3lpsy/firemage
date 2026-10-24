use firemage_wire::{HttpRule, RuleAction, SchemeMatch, UPSTREAM_TIMEOUT_SECS, ValueSource};
use std::collections::BTreeMap;

pub(super) fn parse(text: &str) -> anyhow::Result<HttpRule> {
    let mut words = text.split_whitespace().peekable();
    let action = if words.peek() == Some(&"deny") {
        words.next();
        RuleAction::Deny
    } else if words.peek() == Some(&"allow") {
        words.next();
        RuleAction::Allow
    } else {
        RuleAction::Allow
    };
    let methods = words
        .next()
        .ok_or_else(|| anyhow::anyhow!("rule {text:?}: expected METHODS URL"))?;
    let methods = if methods == "*" {
        Vec::new()
    } else {
        methods
            .split(',')
            .map(|m| m.trim().to_ascii_uppercase())
            .collect()
    };
    let url = words
        .next()
        .ok_or_else(|| anyhow::anyhow!("rule {text:?}: expected a URL after the methods"))?;
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| anyhow::anyhow!("rule {text:?}: URL needs SCHEME://HOST/PATH"))?;
    let scheme = match scheme {
        "any" | "*" => SchemeMatch::Any,
        "http" => SchemeMatch::Http,
        "https" => SchemeMatch::Https,
        other => anyhow::bail!("rule {text:?}: scheme {other:?} is not any, http or https"),
    };
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    // A bare IPv6 literal keeps its colons; only `[v6]:PORT` and `host:PORT` carry a port.
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') || host.ends_with(']') => {
            (host, Some(port.parse::<u16>()?))
        }
        _ => (authority, None),
    };
    let host = host
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(host);
    let mut headers = BTreeMap::new();
    let mut allowed_ips = Vec::new();
    let mut timeout_secs = None;
    let mut routing = super::route::Options::default();
    let mut websocket = None;
    let mut websocket_idle = None;
    let mut clients = None;
    let mut rewrite_host = None;
    for header in words {
        if let Some(list) = header.strip_prefix("clients=") {
            let list = list.split(',').filter(|c| !c.is_empty()).map(str::to_owned);
            anyhow::ensure!(
                clients.replace(list.collect()).is_none(),
                "rule {text:?}: clients repeated"
            );
            continue;
        }
        anyhow::ensure!(
            action == RuleAction::Allow,
            "rule {text:?}: deny rules take only clients="
        );
        if let Some(value) = header.strip_prefix("rewrite=") {
            anyhow::ensure!(
                rewrite_host.replace(value.to_owned()).is_none(),
                "rule {text:?}: rewrite repeated"
            );
            continue;
        }
        if let Some(value) = header.strip_prefix("websocket=") {
            anyhow::ensure!(websocket.is_none(), "rule {text:?}: websocket repeated");
            websocket =
                Some(value.parse::<bool>().map_err(|_| {
                    anyhow::anyhow!("rule {text:?}: websocket must be true or false")
                })?);
            continue;
        }
        if let Some(value) = header.strip_prefix("websocket-idle-timeout=") {
            anyhow::ensure!(
                websocket_idle.is_none(),
                "rule {text:?}: websocket idle timeout repeated"
            );
            let seconds = value.parse::<u32>()?;
            anyhow::ensure!(
                firemage_wire::WEBSOCKET_IDLE_TIMEOUT_SECS.contains(&seconds),
                "rule {text:?}: websocket idle timeout must be 10-86400 seconds"
            );
            websocket_idle = Some(seconds);
            continue;
        }
        if routing.consume(header)? {
            continue;
        }
        if let Some(value) = header.strip_prefix("timeout=") {
            let secs = value
                .parse::<u32>()
                .ok()
                .filter(|secs| UPSTREAM_TIMEOUT_SECS.contains(secs))
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "rule {text:?}: timeout must be {}-{} seconds",
                        UPSTREAM_TIMEOUT_SECS.start(),
                        UPSTREAM_TIMEOUT_SECS.end()
                    )
                })?;
            anyhow::ensure!(
                timeout_secs.replace(secs).is_none(),
                "rule {text:?}: timeout repeated"
            );
            continue;
        }
        if let Some(list) = header.strip_prefix("ips=") {
            for cidr in list.split(',').filter(|c| !c.is_empty()) {
                allowed_ips.push(
                    cidr.parse()
                        .map_err(|_| anyhow::anyhow!("rule {text:?}: bad CIDR {cidr:?}"))?,
                );
            }
            continue;
        }
        let (name, source) = header
            .split_once('=')
            .ok_or_else(|| anyhow::anyhow!("rule {text:?}: header {header:?} needs Name=..."))?;
        let value = match source.split_once(':') {
            Some(("bearer", secret)) => ValueSource::Secret {
                secret: secret.into(),
                prefix: "Bearer ".into(),
            },
            Some(("secret", rest)) => {
                let (secret, prefix) = rest.split_once(':').unwrap_or((rest, ""));
                ValueSource::Secret {
                    secret: secret.into(),
                    prefix: super::escape::decode(prefix)?,
                }
            }
            _ => anyhow::bail!(
                "rule {text:?}: header {header:?} needs bearer:SECRET or secret:SECRET[:PREFIX]"
            ),
        };
        anyhow::ensure!(
            headers.insert(name.to_owned(), value).is_none(),
            "rule {text:?}: header {name} repeated"
        );
    }
    anyhow::ensure!(
        websocket_idle.is_none() || websocket == Some(true),
        "rule {text:?}: websocket-idle-timeout requires websocket=true"
    );
    let websocket = (websocket == Some(true)).then(|| {
        let mut options = firemage_wire::WebSocketOptions::default();
        if let Some(seconds) = websocket_idle {
            options.idle_timeout_secs = seconds;
        }
        options
    });
    Ok(HttpRule {
        resolved: None,
        connection: if action == RuleAction::Allow {
            Some(routing.connection()?)
        } else {
            None
        },
        client_identity: None,
        action,
        headers,
        signing: None,
        host: host.to_owned(),
        port,
        scheme,
        methods,
        path_prefix: path.to_owned(),
        allowed_ips,
        timeout_secs,
        upstream: None,
        websocket,
        clients: clients.unwrap_or_default(),
        rewrite_host,
    })
}
