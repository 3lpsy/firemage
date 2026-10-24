use crate::sink::Redacted;
use hyper::header::{HeaderMap, HeaderName};

pub(crate) const REDACTED: &str = "<redacted>";
const MAX_HEADERS: usize = 64;
const MAX_NAME: usize = 128;
const MAX_VALUE: usize = 512;
const MAX_TOTAL: usize = 8 * 1024;

/// Snapshot of request headers taken BEFORE credential injection: `written` names (rule
/// injections plus the signer's outputs) are masked even when the guest sent its own value,
/// and so are authorization, proxy-authorization, cookie and any sensitive value.
pub(crate) fn snapshot(headers: &HeaderMap, written: &[HeaderName]) -> Redacted {
    let mut out = Redacted::new();
    let mut total = 0;
    for (name, value) in headers.iter().take(MAX_HEADERS) {
        if name.as_str().len() > MAX_NAME {
            continue;
        }
        let masked = value.is_sensitive()
            || written.contains(name)
            || matches!(
                name.as_str(),
                "authorization"
                    | "proxy-authorization"
                    | "cookie"
                    | "sec-websocket-key"
                    | "sec-websocket-accept"
                    | "sec-websocket-protocol"
                    | "sec-websocket-extensions"
            );
        let text = if masked {
            REDACTED.to_owned()
        } else {
            match value.to_str() {
                Ok(text) if text.len() <= MAX_VALUE => text.to_owned(),
                Ok(text) => format!("{}...", &text[..text.floor_char_boundary(MAX_VALUE)]),
                Err(_) => format!("<binary {} bytes>", value.len()),
            }
        };
        total += name.as_str().len() + text.len() + 6;
        if total > MAX_TOTAL {
            break;
        }
        // Repeated names keep the first value; the count is what matters for diagnostics.
        out.entry(name.as_str().to_owned()).or_insert(text);
    }
    out
}

/// Path plus query parameter names only; values are never stored.
pub(crate) fn path_with_query_names(path_and_query: &str) -> String {
    let (path, query) = match path_and_query.split_once('?') {
        Some((path, query)) => (path, query),
        None => return path_and_query.to_owned(),
    };
    let names: Vec<&str> = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| pair.split_once('=').map_or(pair, |(name, _)| name))
        .collect();
    if names.is_empty() {
        path.to_owned()
    } else {
        format!("{path}?{}", names.join("&"))
    }
}

/// Label of a matched HTTP rule: action, target and index, since rules have no name.
pub(crate) fn rule_label(rule: &firemage_egress_policy::HttpRule, index: usize) -> String {
    let port = rule.port.map_or("default".to_owned(), |p| p.to_string());
    format!(
        "{} {}://{}:{port}{}#{index}",
        rule.action.as_str(),
        rule.scheme.as_str(),
        rule.host,
        rule.path_prefix
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use hyper::header::HeaderValue;

    #[test]
    fn query_values_are_dropped_and_names_kept() {
        assert_eq!(
            path_with_query_names("/v1/items?token=abc&limit=5"),
            "/v1/items?token&limit"
        );
        assert_eq!(path_with_query_names("/plain"), "/plain");
        assert_eq!(path_with_query_names("/x?"), "/x");
        assert_eq!(path_with_query_names("/x?flag"), "/x?flag");
    }

    #[test]
    fn snapshot_masks_written_sensitive_and_credential_headers() {
        let mut headers = HeaderMap::new();
        headers.insert("x-trace", HeaderValue::from_static("keep-me"));
        headers.insert("authorization", HeaderValue::from_static("guest-token"));
        headers.insert("cookie", HeaderValue::from_static("session=1"));
        headers.insert("x-api-key", HeaderValue::from_static("guest-key"));
        let mut secret = HeaderValue::from_static("s");
        secret.set_sensitive(true);
        headers.insert("x-signature", secret);
        headers.insert("x-bin", HeaderValue::from_bytes(b"\xff\xfe").unwrap());
        headers.insert("x-long", HeaderValue::from_str(&"a".repeat(600)).unwrap());
        let written = vec![HeaderName::from_static("x-api-key")];
        let out = snapshot(&headers, &written);
        assert_eq!(out["x-trace"], "keep-me");
        for name in ["authorization", "cookie", "x-api-key", "x-signature"] {
            assert_eq!(out[name], REDACTED, "{name}");
        }
        assert_eq!(out["x-bin"], "<binary 2 bytes>");
        assert!(out["x-long"].len() < 600 && out["x-long"].ends_with("..."));
    }
}
