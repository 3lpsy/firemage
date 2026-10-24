use crate::{
    authority, client::Intercepted, denied::ensure_allowed, http::Context, redact, sink::ProxyEvent,
};
use anyhow::Result;
use firemage_egress_policy::HttpScheme;
use hyper::{Request, body::Incoming};

/// The allowed destination of one request and the matched rule.
pub(super) struct Route {
    pub scheme: HttpScheme,
    pub authority: (String, u16),
    pub index: usize,
    /// Canonical path plus the original query; what was checked is what is forwarded.
    pub path_and_query: String,
}

pub(super) fn select(
    request: &Request<Incoming>,
    context: &Context,
    intercepted: Option<Intercepted>,
    event: &mut ProxyEvent,
) -> Result<Route> {
    ensure_allowed!(
        matches!(
            request.method().as_str(),
            "GET" | "HEAD" | "POST" | "PUT" | "DELETE" | "OPTIONS" | "PATCH"
        ),
        "method denied"
    );
    let scheme = if intercepted.is_some() {
        HttpScheme::Https
    } else {
        HttpScheme::Http
    };
    // HTTPS requests inherit their CONNECT label; plain HTTP names its own.
    let (target, client) = match intercepted {
        Some(Intercepted { authority, client }) => (Some(authority), client),
        None => (None, crate::client::label(request.headers())?),
    };
    let default_port = if scheme == HttpScheme::Https { 443 } else { 80 };
    let authority = if let Some(target) = target {
        if let Some(value) = request.uri().authority() {
            ensure_allowed!(
                authority::parse(value.as_str(), 443)? == target,
                "TLS authority mismatch"
            );
        }
        ensure_allowed!(
            request
                .uri()
                .scheme_str()
                .is_none_or(|s| s == "https" || s == "wss"),
            "TLS scheme mismatch"
        );
        target
    } else {
        ensure_allowed!(
            matches!(request.uri().scheme_str(), Some("http" | "ws")),
            "absolute HTTP URI required"
        );
        authority::parse(
            request
                .uri()
                .authority()
                .ok_or_else(|| anyhow::anyhow!("request authority required"))?
                .as_str(),
            80,
        )?
    };
    authority::ensure_host(request, &authority, default_port)
        .map_err(|_| crate::denied::Denied("host header mismatch"))?;
    event.host = Some(authority.0.clone());
    event.port = Some(authority.1);
    let path = firemage_egress_policy::canonical_path(request.uri().path())
        .map_err(|_| crate::denied::Denied("unsafe path"))?;
    let index = match context.policy.decide(
        scheme,
        &authority.0,
        authority.1,
        request.method().as_str(),
        &path,
        client.as_deref(),
    ) {
        firemage_egress_policy::Decision::Allow(index) => index,
        firemage_egress_policy::Decision::Deny(Some(index)) => {
            event.rule = Some(redact::rule_label(&context.policy.rules[index], index));
            return Err(crate::denied::Denied("request denied by rule").into());
        }
        firemage_egress_policy::Decision::Deny(None) => {
            return Err(crate::denied::Denied("request denied by VM policy").into());
        }
    };
    let path_and_query = match request.uri().query() {
        Some(query) => format!("{path}?{query}"),
        None => path,
    };
    Ok(Route {
        scheme,
        authority,
        index,
        path_and_query,
    })
}
