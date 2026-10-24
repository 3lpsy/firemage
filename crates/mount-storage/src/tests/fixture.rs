use axum::{
    Router,
    body::{Body, to_bytes},
    extract::State,
    http::{HeaderMap, Method, Request, Response},
    routing::any,
};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, sync::Arc};
use tokio::sync::Mutex;
#[derive(Clone)]
struct Object {
    data: Vec<u8>,
    metadata: HeaderMap,
}
#[derive(Default)]
struct Storage {
    objects: BTreeMap<String, Object>,
    uploads: BTreeMap<String, (HeaderMap, BTreeMap<u32, Vec<u8>>)>,
    counts: Counts,
    incomplete_listing: bool,
}
type Shared = Arc<Mutex<Storage>>;
#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Counts {
    pub listings: u64,
    pub heads: u64,
    pub body_gets: u64,
}
pub(super) struct Observer(Shared);
impl Observer {
    pub async fn keys(&self) -> Vec<String> {
        self.0.lock().await.objects.keys().cloned().collect()
    }
    pub async fn remove_raw(&self, key: &str) {
        self.0.lock().await.objects.remove(key);
    }
    pub async fn incomplete_listing(&self, enabled: bool) {
        self.0.lock().await.incomplete_listing = enabled;
    }
    pub async fn insert_raw(&self, key: &str, body: &[u8]) {
        self.0.lock().await.objects.insert(
            key.into(),
            Object {
                data: body.to_vec(),
                metadata: HeaderMap::new(),
            },
        );
    }
    pub async fn counts(&self) -> Counts {
        self.0.lock().await.counts
    }
    pub async fn set_metadata(&self, key: &str, entry: &firemage_mount_types::Entry) {
        use base64::Engine;
        let value =
            base64::engine::general_purpose::STANDARD.encode(serde_json::to_vec(entry).unwrap());
        self.0
            .lock()
            .await
            .objects
            .get_mut(key)
            .unwrap()
            .metadata
            .insert(
                super::super::entry_metadata::METADATA,
                value.parse().unwrap(),
            );
    }
    pub async fn replace(&self, key: &str, body: &[u8]) {
        let mut storage = self.0.lock().await;
        let object = storage.objects.get_mut(key).unwrap();
        object.data = body.to_vec();
        object.metadata = HeaderMap::new();
    }
}
pub(super) async fn start() -> (String, tokio::task::JoinHandle<()>) {
    let (endpoint, task, _) = start_tracked().await;
    (endpoint, task)
}
pub(super) async fn start_tracked() -> (String, tokio::task::JoinHandle<()>, Observer) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let shared = Arc::new(Mutex::new(Storage::default()));
    let app = Router::new()
        .fallback(any(handle))
        .with_state(shared.clone());
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (endpoint, task, Observer(shared))
}
fn reply(code: u16, data: impl Into<Body>) -> Response<Body> {
    Response::builder().status(code).body(data.into()).unwrap()
}
fn etag(data: &[u8]) -> String {
    format!("\"{}\"", hex::encode(Sha256::digest(data)))
}
fn path(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut result = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            result.push(u8::from_str_radix(&value[index + 1..index + 3], 16).unwrap());
            index += 3;
        } else {
            result.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(result).unwrap()
}
fn conditional(headers: &HeaderMap, object: Option<&Object>) -> bool {
    if headers.get("if-none-match").is_some_and(|h| h == "*") && object.is_some() {
        return false;
    }
    if let Some(expected) = headers.get("if-match")
        && object.is_none_or(|o| expected != etag(&o.data).as_str())
    {
        return false;
    }
    true
}
async fn handle(State(shared): State<Shared>, request: Request<Body>) -> Response<Body> {
    let (method, uri, headers) = (
        request.method().clone(),
        request.uri().clone(),
        request.headers().clone(),
    );
    assert!(
        headers
            .get("authorization")
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("AWS4-HMAC-SHA256 ")
    );
    let body = to_bytes(request.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap()
        .to_vec();
    assert_eq!(
        headers.get("x-amz-content-sha256").unwrap(),
        hex::encode(Sha256::digest(&body)).as_str()
    );
    let key = path(uri.path())
        .strip_prefix("/files/")
        .unwrap_or("")
        .to_owned();
    let query = url::form_urlencoded::parse(uri.query().unwrap_or("").as_bytes())
        .into_owned()
        .collect::<BTreeMap<_, _>>();
    let mut storage = shared.lock().await;
    if query.contains_key("list-type") {
        storage.counts.listings += 1;
        if storage.incomplete_listing {
            return reply(
                200,
                "<ListBucketResult><IsTruncated>true</IsTruncated></ListBucketResult>",
            );
        }
        let prefix = query.get("prefix").unwrap();
        let max = query
            .get("max-keys")
            .and_then(|v| v.parse().ok())
            .unwrap_or(1000);
        let mut xml = String::from("<ListBucketResult><IsTruncated>false</IsTruncated>");
        for (key, object) in storage
            .objects
            .iter()
            .filter(|(key, _)| key.starts_with(prefix))
            .take(max)
        {
            xml.push_str(&format!(
                "<Contents><Key>{}</Key><ETag>{}</ETag><Size>{}</Size></Contents>",
                quick_xml::escape::escape(key),
                quick_xml::escape::escape(etag(&object.data)),
                object.data.len()
            ));
        }
        xml.push_str("</ListBucketResult>");
        return reply(200, xml);
    }
    if method == Method::POST && query.contains_key("uploads") {
        let id = uuid::Uuid::new_v4().to_string();
        storage
            .uploads
            .insert(id.clone(), (headers, BTreeMap::new()));
        return reply(
            200,
            format!(
                "<InitiateMultipartUploadResult><UploadId>{id}</UploadId></InitiateMultipartUploadResult>"
            ),
        );
    }
    if let Some(id) = query.get("uploadId") {
        if method == Method::DELETE {
            return reply(
                if storage.uploads.remove(id).is_some() {
                    204
                } else {
                    404
                },
                "",
            );
        }
        if method == Method::PUT {
            let Some((_, parts)) = storage.uploads.get_mut(id) else {
                return reply(404, "");
            };
            let tag = etag(&body);
            parts.insert(query["partNumber"].parse().unwrap(), body);
            return Response::builder()
                .status(200)
                .header("etag", tag)
                .body(Body::empty())
                .unwrap();
        }
        if method == Method::POST {
            if !conditional(&headers, storage.objects.get(&key)) {
                return reply(412, "");
            }
            let Some((metadata, parts)) = storage.uploads.remove(id) else {
                return reply(404, "");
            };
            let data = parts.into_values().flatten().collect::<Vec<_>>();
            let tag = etag(&data);
            storage.objects.insert(key, Object { data, metadata });
            return reply(
                200,
                format!(
                    "<CompleteMultipartUploadResult><ETag>{}</ETag></CompleteMultipartUploadResult>",
                    quick_xml::escape::escape(&tag)
                ),
            );
        }
    }
    if !conditional(&headers, storage.objects.get(&key)) {
        return reply(412, "");
    }
    if method == Method::PUT {
        let tag = etag(&body);
        storage.objects.insert(
            key,
            Object {
                data: body,
                metadata: headers,
            },
        );
        return Response::builder()
            .status(200)
            .header("etag", tag)
            .body(Body::empty())
            .unwrap();
    }
    if method == Method::DELETE {
        storage.objects.remove(&key);
        return reply(204, "");
    }
    if method == Method::GET || method == Method::HEAD {
        if method == Method::GET {
            storage.counts.body_gets += 1;
        } else {
            storage.counts.heads += 1;
        }
        let Some(object) = storage.objects.get(&key) else {
            return reply(404, "");
        };
        let mut reply = Response::builder()
            .status(200)
            .header("etag", etag(&object.data))
            .header("content-length", object.data.len());
        for name in [
            super::super::entry_metadata::METADATA,
            "x-amz-meta-firemage-entry-ref",
        ] {
            if let Some(value) = object.metadata.get(name) {
                reply = reply.header(name, value)
            }
        }
        return reply
            .body(if method == Method::HEAD {
                Body::empty()
            } else {
                Body::from(object.data.clone())
            })
            .unwrap();
    }
    reply(400, "")
}
