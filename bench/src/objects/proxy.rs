use super::http::send;
use super::oracle::{ObjectView, object_oracle};
use super::server::{Handler, Request, Response, Server};
use super::sigv4::signed_request;
use super::xml::{count, texts};
use crate::error::{Failure, Outcome};
use crate::oracle::Snapshot;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};

const DROPPED: [&str; 3] = ["transfer-encoding", "connection", "content-length"];

fn label(request: &Request) -> String {
    let query = request.query();
    if query.contains_key("list-type") {
        return "LIST".into();
    }
    if query.contains_key("uploads") && request.method == "POST" {
        return "MULTIPART_CREATE".into();
    }
    if query.contains_key("uploadId") {
        let multipart = match request.method.as_str() {
            "PUT" => Some("MULTIPART_PART"),
            "POST" => Some("MULTIPART_COMPLETE"),
            "DELETE" => Some("MULTIPART_ABORT"),
            _ => None,
        };
        if let Some(multipart) = multipart {
            return multipart.into();
        }
    }
    request.method.clone()
}

/// Forwards verbatim, so the signed Host header still matches, and relays the upstream reply.
fn forward(upstream: SocketAddr, request: Request) -> Response {
    let Ok(reply) = send(
        upstream,
        &request.method,
        &request.target,
        &request.headers,
        &request.body,
    ) else {
        return Response::new(502, Vec::new());
    };
    let mut response = Response::new(reply.status, Vec::new());
    for (name, value) in reply
        .headers
        .iter()
        .filter(|(name, _)| !DROPPED.contains(&name.to_ascii_lowercase().as_str()))
    {
        response = response.with(name, value);
    }
    if request.method == "HEAD" {
        response.length = Some(
            reply
                .header("content-length")
                .and_then(|value| value.parse().ok())
                .unwrap_or(0),
        );
    } else {
        response.body = reply.body;
    }
    response
}

/// A loopback proxy in front of Garage that counts each S3 operation by kind.
pub struct CountingProxy {
    counts: Arc<Mutex<BTreeMap<String, u64>>>,
    server: Server,
}

impl CountingProxy {
    pub fn start(upstream_port: u16) -> Outcome<Self> {
        let counts: Arc<Mutex<BTreeMap<String, u64>>> = Arc::default();
        let (shared, upstream) = (
            Arc::clone(&counts),
            SocketAddr::from(([127, 0, 0, 1], upstream_port)),
        );
        let handler: Handler = Arc::new(move |request| {
            *shared
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .entry(label(&request))
                .or_default() += 1;
            forward(upstream, request)
        });
        Ok(Self {
            counts,
            server: Server::start(handler)?,
        })
    }

    pub fn endpoint(&self) -> String {
        self.server.endpoint()
    }

    pub fn clear(&self) {
        self.counts
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clear();
    }

    pub fn counts(&self) -> Value {
        json!(
            *self
                .counts
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
        )
    }

    pub fn close(&mut self) {
        self.server.close();
    }
}

/// Lists, downloads and checks every Garage object and refuses orphan multipart uploads.
pub fn verify_garage(
    endpoint: &str,
    access: &str,
    secret: &str,
    root: &Path,
    expected: &Snapshot,
) -> Outcome<()> {
    let directory = root.join("object-oracle");
    fs::create_dir_all(&directory)?;
    let listing = String::from_utf8_lossy(
        &signed_request(
            endpoint,
            access,
            secret,
            "GET",
            "",
            "list-type=2&max-keys=1000",
        )?
        .body,
    )
    .into_owned();
    if texts(&listing, "IsTruncated")
        .iter()
        .any(|value| value == "true")
    {
        return Err(Failure::failed(
            "Garage oracle listing exceeded the declared small corpus",
        ));
    }
    let mut objects = BTreeMap::new();
    for (number, key) in texts(&listing, "Key").into_iter().enumerate() {
        let reply = signed_request(endpoint, access, secret, "GET", &key, "")?;
        let path = directory.join(number.to_string());
        fs::write(&path, &reply.body)?;
        let metadata = reply
            .headers
            .iter()
            .map(|(name, value)| (name.to_ascii_lowercase(), value.clone()))
            .filter(|(name, _)| name.starts_with("x-amz-meta-"))
            .collect();
        objects.insert(key, ObjectView { path, metadata });
    }
    let uploads = String::from_utf8_lossy(
        &signed_request(endpoint, access, secret, "GET", "", "uploads=")?.body,
    )
    .into_owned();
    object_oracle(&objects, count(&uploads, "Upload") > 0, expected)
}
