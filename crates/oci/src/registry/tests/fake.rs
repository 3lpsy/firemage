use super::{
    fixtures::{Server, digest},
    images::TestImage,
};
use crate::{Cache, RegistryCredentials, RegistryOptions};
use axum::{
    Router,
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

/// `robot:secret` as sent after a Basic challenge, or the configured robot token.
const AUTH: [&str; 2] = ["Basic cm9ib3Q6c2VjcmV0", "Bearer robot-token"];

pub(super) fn robot(password: &str) -> RegistryCredentials {
    RegistryCredentials::Basic {
        username: "robot".into(),
        password: password.into(),
    }
}

/// A configured bearer token, sent on every request without waiting for a challenge.
pub(super) fn token(token: &str) -> RegistryCredentials {
    RegistryCredentials::Bearer {
        token: token.into(),
    }
}

/// How the fake registry answers HEAD.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Heads {
    /// Like GET without a body, including auth.
    Normal,
    /// A fixed status after auth, such as 405.
    Status(StatusCode),
    /// 200 with no digest header and no auth, as a catch-all front end might.
    OpenWithoutDigest,
    /// 200 with the digest header but no auth, as an unprotected HEAD route might.
    Open,
}

#[derive(Clone)]
struct Shared {
    files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    log: Arc<Mutex<Vec<(Method, String, u16)>>>,
    auth: bool,
    heads: Heads,
}

/// A registry serving a mutable path table, optionally behind Basic auth, that logs every
/// request as (method, path, status).
pub(super) struct Fake {
    pub server: Server,
    shared: Shared,
}

impl Fake {
    pub async fn start(auth: bool, heads: Heads) -> Self {
        let shared = Shared {
            files: Arc::default(),
            log: Arc::default(),
            auth,
            heads,
        };
        let router = Router::new().fallback(handle).with_state(shared.clone());
        Self {
            server: Server::start(router).await,
            shared,
        }
    }
    pub fn put(&self, path: String, body: Vec<u8>) {
        self.shared.files.lock().unwrap().insert(path, body);
    }
    /// Serves every document and blob of `image` by digest under `repository`.
    pub fn add(&self, repository: &str, image: &TestImage) {
        let base = format!("/v2/{repository}");
        let mut documents = vec![
            ("manifests", image.manifest.clone()),
            ("blobs", image.config.clone()),
        ];
        documents.extend(image.index.iter().map(|index| ("manifests", index.clone())));
        documents.extend(
            image
                .layers
                .iter()
                .map(|layer| ("blobs", layer.blob.clone())),
        );
        for (kind, body) in documents {
            self.put(format!("{base}/{kind}/{}", digest(&body)), body);
        }
    }
    pub fn tag(&self, repository: &str, tag: &str, image: &TestImage) {
        let path = format!("/v2/{repository}/manifests/{tag}");
        self.put(path, image.root().to_vec());
    }
    pub fn reference(&self, repository: &str, suffix: &str) -> String {
        let host = self.server.origin.trim_start_matches("https://");
        format!("{host}/{repository}{suffix}")
    }
    /// Requests since the last call.
    pub fn take_log(&self) -> Vec<(Method, String, u16)> {
        std::mem::take(&mut *self.shared.log.lock().unwrap())
    }
    /// Pulls `image` into a fresh staging parent and checks that staging leaves nothing behind.
    pub async fn pull(
        &self,
        image: &str,
        cache: &Cache,
        credentials: RegistryCredentials,
        max_bytes: u64,
    ) -> anyhow::Result<()> {
        let parent = tempfile::tempdir().unwrap();
        let options = RegistryOptions {
            credentials,
            ca_pem: Some(self.server.pem.clone()),
            cache: Some(cache.clone()),
            ..Default::default()
        };
        let outcome = match crate::unpack(image, parent.path(), &options, max_bytes, None).await {
            Ok(image) => image
                .has_file("/etc/layer-0")
                .map(|found| assert!(found, "the first layer was not applied")),
            Err(error) => Err(error),
        };
        assert_eq!(std::fs::read_dir(parent.path()).unwrap().count(), 0);
        outcome
    }
}

async fn handle(
    State(shared): State<Shared>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let path = uri.path().to_owned();
    let response = respond(&shared, &method, &path, &headers);
    let status = response.status().as_u16();
    shared.log.lock().unwrap().push((method, path, status));
    response
}

fn respond(shared: &Shared, method: &Method, path: &str, headers: &HeaderMap) -> Response {
    let head = *method == Method::HEAD;
    let open = head && matches!(shared.heads, Heads::Open | Heads::OpenWithoutDigest);
    let is_authorized = headers
        .get(header::AUTHORIZATION)
        .is_some_and(|value| AUTH.iter().any(|auth| value == auth));
    if shared.auth && !open && !is_authorized {
        let challenge = [(header::WWW_AUTHENTICATE, "Basic realm=\"test\"")];
        return (StatusCode::UNAUTHORIZED, challenge).into_response();
    }
    if head && let Heads::Status(status) = shared.heads {
        return status.into_response();
    }
    let Some(body) = shared.files.lock().unwrap().get(path).cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let digest = [("docker-content-digest", digest(&body))];
    match (head, shared.heads) {
        (true, Heads::OpenWithoutDigest) => StatusCode::OK.into_response(),
        (true, _) => digest.into_response(),
        (false, _) => (digest, body).into_response(),
    }
}

/// Paths of `method` requests in `log`.
pub(super) fn paths(log: &[(Method, String, u16)], method: Method) -> Vec<String> {
    log.iter()
        .filter(|(m, ..)| *m == method)
        .map(|(_, path, _)| path.clone())
        .collect()
}
