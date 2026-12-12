use crate::{App, error::Error};
use axum::{
    body::{Body, Bytes},
    extract::State,
    http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use sha2::{Digest, Sha256};
use std::path::Path;
#[cfg(not(feature = "packaged"))]
use std::sync::OnceLock;
#[cfg(not(feature = "packaged"))]
include!(concat!(env!("OUT_DIR"), "/webui.rs"));

// Strong validators for the embedded bundle, hashed once on first use.
#[cfg(not(feature = "packaged"))]
static EMBEDDED_TAGS: OnceLock<Vec<String>> = OnceLock::new();

struct Asset {
    body: Bytes,
    tag: String,
}

pub(crate) async fn serve(
    State(app): State<App>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let path = uri.path();
    if path == "/v1" || path.starts_with("/v1/") || path == "/api" || path.starts_with("/api/") {
        return Error(StatusCode::NOT_FOUND, "API route not found".into()).into_response();
    }
    if !matches!(method, Method::GET | Method::HEAD) {
        return Error(
            StatusCode::METHOD_NOT_ALLOWED,
            "GET or HEAD required".into(),
        )
        .into_response();
    }
    if is_websocket_upgrade(&headers) {
        return Error(StatusCode::NOT_FOUND, "WebSocket route not found".into()).into_response();
    }
    let name = path.trim_start_matches('/');
    if name.contains(['%', '\\', '\0']) || name.split('/').any(|part| part == "." || part == "..") {
        return Error(StatusCode::BAD_REQUEST, "invalid asset path".into()).into_response();
    }
    let target = if name.is_empty() { "index.html" } else { name };
    let asset = load(&app, target).await;
    let (name, asset) = match asset {
        Some(asset) => (target, asset),
        None if target == "index.html" => return unavailable(),
        None if Path::new(target).extension().is_none() => match load(&app, "index.html").await {
            Some(asset) => ("index.html", asset),
            None => return unavailable(),
        },
        None => return Error(StatusCode::NOT_FOUND, "asset not found".into()).into_response(),
    };
    let Ok(tag) = HeaderValue::from_str(&asset.tag) else {
        return Error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "invalid asset entity tag".into(),
        )
        .into_response();
    };
    // `no-cache` still revalidates every load, and a matching tag answers without the body.
    if is_fresh(&headers, &asset.tag) {
        let mut response = StatusCode::NOT_MODIFIED.into_response();
        response.headers_mut().insert(header::ETAG, tag);
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        return response;
    }
    let size = asset.body.len();
    let mut response = if method == Method::HEAD {
        Body::empty()
    } else {
        Body::from(asset.body)
    }
    .into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime(name)));
    response
        .headers_mut()
        .insert(header::CONTENT_LENGTH, size.into());
    response.headers_mut().insert(header::ETAG, tag);
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response
}

fn is_websocket_upgrade(headers: &HeaderMap) -> bool {
    headers
        .get(header::UPGRADE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("websocket"))
}

// Weak comparison, as `If-None-Match` specifies: a `W/` prefix still matches.
fn is_fresh(headers: &HeaderMap, tag: &str) -> bool {
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .any(|candidate| candidate == "*" || candidate.trim_start_matches("W/") == tag)
}

fn entity_tag(bytes: &[u8]) -> String {
    format!("\"{:x}\"", Sha256::digest(bytes))
}

async fn load(app: &App, name: &str) -> Option<Asset> {
    if let Some(directory) = &app.runtime.config.webui_dir {
        let root = tokio::fs::canonicalize(directory).await.ok()?;
        let file = tokio::fs::canonicalize(root.join(name)).await.ok()?;
        if !file.starts_with(&root) {
            return None;
        }
        let bytes = tokio::fs::read(file).await.ok()?;
        let tag = entity_tag(&bytes);
        return Some(Asset {
            body: Bytes::from(bytes),
            tag,
        });
    }
    embedded(name)
}

#[cfg(feature = "packaged")]
fn embedded(name: &str) -> Option<Asset> {
    let asset = firemage_package::web().ok()?.get(name)?;
    Some(Asset {
        body: asset.body.clone(),
        tag: asset.etag.clone(),
    })
}

#[cfg(not(feature = "packaged"))]
fn embedded(name: &str) -> Option<Asset> {
    let index = EMBEDDED.iter().position(|(path, _)| *path == name)?;
    let tags = EMBEDDED_TAGS.get_or_init(|| {
        EMBEDDED
            .iter()
            .map(|(_, bytes)| entity_tag(bytes))
            .collect()
    });
    Some(Asset {
        body: Bytes::from_static(EMBEDDED[index].1),
        tag: tags[index].clone(),
    })
}

fn unavailable() -> Response {
    Error(
        StatusCode::SERVICE_UNAVAILABLE,
        "Web UI bundle unavailable; run just cargo-ui-build before building Firemage".into(),
    )
    .into_response()
}
fn mime(name: &str) -> &'static str {
    match Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
    {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("json") => "application/json",
        _ => "application/octet-stream",
    }
}
