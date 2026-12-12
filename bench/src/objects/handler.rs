use super::server::{Request, Response};
use super::store::{Shared, State, Upload, etag};
use super::xml::{escape, texts};
use crate::jsonio::{digest, digest_bytes};
use std::collections::BTreeMap;
use std::fs;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

fn count(state: &mut State, label: &str) {
    *state.counts.entry(label.to_owned()).or_default() += 1;
}

fn metadata(request: &Request) -> BTreeMap<String, String> {
    request
        .headers
        .iter()
        .map(|(name, value)| (name.to_ascii_lowercase(), value.clone()))
        .filter(|(name, _)| name.starts_with("x-amz-meta-"))
        .collect()
}

/// If-None-Match `*` refuses an existing key; If-Match must name the current ETag.
fn is_conditional(request: &Request, etag: Option<&str>) -> bool {
    if request.header("if-none-match") == Some("*") && etag.is_some() {
        return false;
    }
    request
        .header("if-match")
        .is_none_or(|expected| etag == Some(expected))
}

pub(super) fn handle(shared: &Shared, request: Request) -> std::io::Result<Response> {
    thread::sleep(Duration::from_micros(
        shared.latency_us.load(Ordering::SeqCst),
    ));
    let key = super::http::unquote(request.path(), false);
    let key = key.strip_prefix("/files/").unwrap_or(&key).to_owned();
    let query = request.query();
    let signed = request
        .header("authorization")
        .is_some_and(|value| value.starts_with("AWS4-HMAC-SHA256 "));
    if !signed
        || request.header("x-amz-content-sha256") != Some(digest_bytes(&request.body).as_str())
    {
        return Ok(Response::new(403, Vec::new()));
    }
    let mut state = shared.lock();
    if query.contains_key("list-type") {
        count(&mut state, "LIST");
        let prefix = query.get("prefix").map_or("", String::as_str);
        let after = query.get("continuation-token").map_or("", String::as_str);
        let keys: Vec<&String> = state
            .objects
            .keys()
            .filter(|name| name.starts_with(prefix) && name.as_str() > after)
            .collect();
        let maximum = query
            .get("max-keys")
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(1000)
            .min(1000);
        let selected = &keys[..maximum.min(keys.len())];
        let more = keys.len() > selected.len();
        let mut xml = format!("<ListBucketResult><IsTruncated>{more}</IsTruncated>");
        if let (true, Some(last)) = (more, selected.last()) {
            xml += &format!(
                "<NextContinuationToken>{}</NextContinuationToken>",
                escape(last)
            );
        }
        for name in selected {
            let item = &state.objects[*name];
            let size = fs::metadata(&item.path)?.len();
            xml += &format!(
                "<Contents><Key>{}</Key><ETag>{}</ETag><Size>{size}</Size></Contents>",
                escape(name),
                escape(&item.etag)
            );
        }
        return Ok(Response::new(200, xml + "</ListBucketResult>"));
    }
    if query.contains_key("uploads") && request.method == "POST" {
        count(&mut state, "MULTIPART_CREATE");
        let identity = uuid::Uuid::new_v4().simple().to_string();
        state.uploads.insert(
            identity.clone(),
            Upload {
                key,
                parts: BTreeMap::new(),
                metadata: metadata(&request),
            },
        );
        return Ok(Response::new(
            200,
            format!(
                "<InitiateMultipartUploadResult><UploadId>{identity}</UploadId></InitiateMultipartUploadResult>"
            ),
        ));
    }
    if let Some(identity) = query.get("uploadId") {
        return multipart(shared, &mut state, &request, &key, identity, &query);
    }
    count(&mut state, &request.method);
    let current = state.objects.get(&key).map(|item| item.etag.clone());
    if !is_conditional(&request, current.as_deref()) {
        return Ok(Response::new(412, Vec::new()));
    }
    match request.method.as_str() {
        "PUT" => {
            shared.put(&mut state, &key, &request.body, metadata(&request))?;
            let tag = state.objects[&key].etag.clone();
            Ok(Response::new(200, Vec::new()).with("ETag", &tag))
        }
        "DELETE" => {
            if let Some(item) = state.objects.remove(&key) {
                fs::remove_file(item.path)?;
            }
            Ok(Response::new(204, Vec::new()))
        }
        "GET" | "HEAD" => {
            let Some(item) = state.objects.get(&key) else {
                return Ok(Response::new(404, Vec::new()));
            };
            let mut response = Response::new(200, Vec::new()).with("ETag", &item.etag);
            for (name, value) in &item.metadata {
                response = response.with(name, value);
            }
            response.length = Some(fs::metadata(&item.path)?.len());
            if request.method == "GET" {
                response.body = fs::read(&item.path)?;
            }
            Ok(response)
        }
        _ => Ok(Response::new(400, Vec::new())),
    }
}

fn multipart(
    shared: &Shared,
    state: &mut State,
    request: &Request,
    key: &str,
    identity: &str,
    query: &BTreeMap<String, String>,
) -> std::io::Result<Response> {
    if state
        .uploads
        .get(identity)
        .is_none_or(|upload| upload.key != key)
    {
        return Ok(Response::new(404, Vec::new()));
    }
    match request.method.as_str() {
        "DELETE" => {
            count(state, "MULTIPART_ABORT");
            let Some(upload) = state.uploads.remove(identity) else {
                return Ok(Response::new(404, Vec::new()));
            };
            upload.parts.values().try_for_each(fs::remove_file)?;
            Ok(Response::new(204, Vec::new()))
        }
        "PUT" => {
            count(state, "MULTIPART_PART");
            let Some(number) = query
                .get("partNumber")
                .and_then(|value| value.parse::<u64>().ok())
            else {
                return Ok(Response::new(400, Vec::new()));
            };
            let Some(upload) = state.uploads.get_mut(identity) else {
                return Ok(Response::new(404, Vec::new()));
            };
            let target = shared.fresh();
            fs::write(&target, &request.body)?;
            if let Some(previous) = upload.parts.insert(number, target) {
                fs::remove_file(previous)?;
            }
            Ok(Response::new(200, Vec::new()).with("ETag", &etag(&request.body)))
        }
        "POST" => {
            count(state, "MULTIPART_COMPLETE");
            if shared.fail_completion.load(Ordering::SeqCst) {
                return Ok(Response::new(
                    500,
                    "<Error><Code>InternalError</Code></Error>",
                ));
            }
            let current = state.objects.get(key).map(|item| item.etag.clone());
            if !is_conditional(request, current.as_deref()) {
                return Ok(Response::new(412, Vec::new()));
            }
            let document = String::from_utf8_lossy(&request.body);
            let parts = texts(&document, "Part");
            let upload = &state.uploads[identity];
            let mut combined = Vec::new();
            let mut numbers = Vec::new();
            for part in &parts {
                let (number, tag) = (texts(part, "PartNumber"), texts(part, "ETag"));
                let Some(number) = number
                    .first()
                    .and_then(|value| value.trim().parse::<u64>().ok())
                else {
                    return Ok(Response::new(400, Vec::new()));
                };
                let Some(path) = upload.parts.get(&number) else {
                    return Ok(Response::new(400, Vec::new()));
                };
                if tag.first().map(String::as_str)
                    != Some(
                        format!("\"{}\"", digest(path).map_err(std::io::Error::other)?).as_str(),
                    )
                {
                    return Ok(Response::new(400, Vec::new()));
                }
                numbers.push(number);
                combined.extend(fs::read(path)?);
            }
            if numbers != upload.parts.keys().copied().collect::<Vec<_>>() {
                return Ok(Response::new(400, Vec::new()));
            }
            let Some(upload) = state.uploads.remove(identity) else {
                return Ok(Response::new(404, Vec::new()));
            };
            shared.put(state, key, &combined, upload.metadata)?;
            upload.parts.values().try_for_each(fs::remove_file)?;
            let tag = escape(&state.objects[key].etag);
            Ok(Response::new(
                200,
                format!(
                    "<CompleteMultipartUploadResult><ETag>{tag}</ETag></CompleteMultipartUploadResult>"
                ),
            ))
        }
        _ => Ok(Response::new(400, Vec::new())),
    }
}
