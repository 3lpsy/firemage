use hyper::{
    Request,
    header::{CONNECTION, HOST, HeaderMap, HeaderName, HeaderValue},
};
use std::io;
pub(super) fn authority<B>(request: &Request<B>, secure: bool) -> io::Result<(String, String)> {
    let values: Vec<_> = request.headers().get_all(HOST).iter().collect();
    if values.len() > 1 {
        return Err(io::Error::other("duplicate Host"));
    }
    let header = values
        .first()
        .map(|v| v.to_str())
        .transpose()
        .map_err(|_| io::Error::other("invalid Host"))?;
    let uri = request.uri().authority().map(|v| v.as_str());
    if header
        .zip(uri)
        .is_some_and(|(a, b)| !a.eq_ignore_ascii_case(b))
    {
        return Err(io::Error::other("authority mismatch"));
    }
    if request
        .uri()
        .scheme_str()
        .is_some_and(|v| v != if secure { "https" } else { "http" })
    {
        return Err(io::Error::other("scheme mismatch"));
    }
    let value = header
        .or(uri)
        .ok_or_else(|| io::Error::other("missing Host"))?;
    let (host, port) = value
        .split_once(':')
        .map_or((value, None), |(a, b)| (a, Some(b)));
    if port.is_some_and(|p| {
        p.is_empty()
            || !p.bytes().all(|b| b.is_ascii_digit())
            || p.parse::<u16>().map_or(true, |n| n == 0)
    }) {
        return Err(io::Error::other("invalid authority port"));
    }
    let hostname = firemage_svcmap::normalize_hostname(host).map_err(io::Error::other)?;
    Ok((hostname, value.to_ascii_lowercase()))
}
pub(super) fn clean(headers: &mut HeaderMap, upgrade: bool) -> io::Result<()> {
    let mut nominated = Vec::new();
    for value in headers.get_all(CONNECTION) {
        let value = value
            .to_str()
            .map_err(|_| io::Error::other("invalid Connection"))?;
        for token in value.split(',').map(str::trim) {
            let name = HeaderName::from_bytes(token.as_bytes())
                .map_err(|_| io::Error::other("invalid Connection nomination"))?;
            if matches!(
                name.as_str(),
                "host" | "content-length" | "transfer-encoding" | "authorization" | "cookie"
            ) || name.as_str().starts_with("sec-websocket-")
            {
                return Err(io::Error::other("unsafe Connection nomination"));
            }
            nominated.push(name);
        }
    }
    for name in nominated {
        headers.remove(name);
    }
    for name in [
        "connection",
        "keep-alive",
        "proxy-authenticate",
        "proxy-authorization",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
    ] {
        headers.remove(name);
    }
    if upgrade {
        headers.insert(CONNECTION, HeaderValue::from_static("upgrade"));
        headers.insert("upgrade", HeaderValue::from_static("websocket"));
    }
    Ok(())
}
pub(super) fn forwarded(
    headers: &mut HeaderMap,
    peer: std::net::SocketAddr,
    secure: bool,
    authority: &str,
) -> io::Result<()> {
    let remove: Vec<_> = headers
        .keys()
        .filter(|name| name.as_str() == "forwarded" || name.as_str().starts_with("x-forwarded-"))
        .cloned()
        .collect();
    for name in remove {
        headers.remove(name);
    }
    headers.insert(
        "x-forwarded-for",
        HeaderValue::from_str(&peer.ip().to_string()).map_err(io::Error::other)?,
    );
    headers.insert(
        "x-forwarded-proto",
        HeaderValue::from_static(if secure { "https" } else { "http" }),
    );
    headers.insert(
        "x-forwarded-host",
        HeaderValue::from_str(authority).map_err(io::Error::other)?,
    );
    Ok(())
}

// Trailers cannot replace routing, framing, credentials, or trusted proxy metadata.
pub(super) fn clean_trailers(headers: &mut HeaderMap) -> io::Result<()> {
    clean(headers, false)?;
    let remove = headers
        .keys()
        .filter(|name| {
            matches!(
                name.as_str(),
                "host" | "content-length" | "authorization" | "cookie" | "forwarded"
            ) || name.as_str().starts_with("x-forwarded-")
        })
        .cloned()
        .collect::<Vec<_>>();
    for name in remove {
        headers.remove(name);
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/headers_tests.rs"]
mod tests;
