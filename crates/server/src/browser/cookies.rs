use crate::{
    App,
    error::{Error, Result},
};
use axum::{
    http::{HeaderMap, StatusCode, header},
    response::Response,
};

/// The browser session and OIDC state cookies. On an HTTPS origin their names take the
/// `__Host-` prefix, which browsers refuse from any other host, so a sibling cannot plant one.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cookie {
    Session,
    Oidc,
}
impl Cookie {
    pub(crate) fn name(self, app: &App) -> &'static str {
        match (self, is_https(app)) {
            (Self::Session, true) => "__Host-firemage_session",
            (Self::Session, false) => "firemage_session",
            (Self::Oidc, true) => "__Host-firemage_oidc",
            (Self::Oidc, false) => "firemage_oidc",
        }
    }
}

pub(crate) fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|header| header.to_str().ok())
        .flat_map(|header| header.split(';'))
        .filter_map(|part| part.trim().split_once('='))
        .filter(|(key, value)| *key == name && !value.is_empty())
        .map(|(_, value)| value);
    let first = values.next()?;
    // Reject ambiguous cookies rather than choosing an attacker-controlled path.
    (values.next().is_none() && first.len() <= 128).then_some(first)
}

pub(super) fn origin(app: &App) -> Result<String> {
    let config = &app.runtime.config;
    let value = config.public_url.clone().unwrap_or_else(|| {
        format!(
            "{}://{}",
            if config.tls_cert.is_some() {
                "https"
            } else {
                "http"
            },
            config
                .listen
                .as_deref()
                .unwrap_or(firemage_config::DEFAULT_LISTEN)
        )
    });
    let url = reqwest::Url::parse(&value).map_err(anyhow::Error::from)?;
    // The public URL is host configuration, so a bad one is the host's failure.
    let is_allowed = url.scheme() == "https"
        || (url.scheme() == "http"
            && url.host_str().is_some_and(|host| {
                host == "localhost"
                    || host
                        .trim_matches(['[', ']'])
                        .parse::<std::net::IpAddr>()
                        .is_ok_and(|ip| ip.to_canonical().is_loopback())
            }));
    if !is_allowed {
        return Err(
            anyhow::anyhow!("browser login requires an HTTPS public URL or loopback HTTP").into(),
        );
    }
    Ok(url.origin().ascii_serialization())
}

pub(crate) fn ensure_origin(app: &App, headers: &HeaderMap) -> Result<()> {
    let supplied = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok());
    if supplied != Some(origin(app)?.as_str()) {
        return Err(Error(
            StatusCode::FORBIDDEN,
            "same-origin browser request required".into(),
        ));
    }
    Ok(())
}

pub(crate) fn csrf(token: &str) -> String {
    firemage_auth::token_hash(&format!("firemage-browser-csrf:{token}"))
}

pub(crate) fn ensure_csrf(app: &App, headers: &HeaderMap, token: &str) -> Result<()> {
    ensure_origin(app, headers)?;
    let expected = csrf(token);
    if headers
        .get("x-csrf-token")
        .and_then(|value| value.to_str().ok())
        != Some(&expected)
    {
        return Err(Error(
            StatusCode::FORBIDDEN,
            "browser CSRF token required".into(),
        ));
    }
    Ok(())
}

fn is_https(app: &App) -> bool {
    origin(app).is_ok_and(|origin| origin.starts_with("https:"))
}

pub(super) fn set_cookie(app: &App, cookie: Cookie, token: &str, ttl: i64) -> Result<String> {
    let secure = if origin(app)?.starts_with("https:") {
        "; Secure"
    } else {
        ""
    };
    let same_site = if cookie == Cookie::Oidc {
        "Lax"
    } else {
        "Strict"
    };
    let name = cookie.name(app);
    Ok(format!(
        "{name}={token}; Path=/; HttpOnly; SameSite={same_site}; Max-Age={ttl}{secure}"
    ))
}

const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

/// Built once at startup. A RUM site joins `connect-src`; without one the policy is unchanged.
pub(crate) fn content_security_policy(rum: &firemage_config::Rum) -> axum::http::HeaderValue {
    match rum.connect_origin() {
        Some(origin) => axum::http::HeaderValue::from_str(&CONTENT_SECURITY_POLICY.replacen(
            "connect-src 'self';",
            &format!("connect-src 'self' {origin};"),
            1,
        ))
        .unwrap_or(axum::http::HeaderValue::from_static(
            CONTENT_SECURITY_POLICY,
        )),
        None => axum::http::HeaderValue::from_static(CONTENT_SECURITY_POLICY),
    }
}

pub(crate) async fn security_headers(
    axum::extract::State(policy): axum::extract::State<axum::http::HeaderValue>,
    mut response: Response,
) -> Response {
    let headers = response.headers_mut();
    for (name, value) in [
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "no-referrer"),
        (
            "permissions-policy",
            "camera=(), microphone=(), geolocation=()",
        ),
        ("cache-control", "no-store"),
    ] {
        headers
            .entry(axum::http::HeaderName::from_static(name))
            .or_insert(axum::http::HeaderValue::from_static(value));
    }
    headers
        .entry(axum::http::header::CONTENT_SECURITY_POLICY)
        .or_insert(policy);
    response
}
