use crate::S3Storage;
use firemage_trace_context::{Operation, Unit, note_peer, note_status};
use reqwest::{Method, Response, header::HeaderMap};

/// The unit an object-store request is: a listing, a read, a write or a delete.
fn unit_of(method: &Method, key: &str, query: &[(&str, &str)]) -> Operation {
    match *method {
        Method::GET if key.is_empty() && !query.is_empty() => Operation::StorageList,
        Method::GET | Method::HEAD => Operation::StorageGet,
        Method::DELETE => Operation::StorageDelete,
        _ => Operation::StoragePut,
    }
}

impl S3Storage {
    /// One client span per object-store request inside a traced unit. The line names the bucket
    /// host only: object keys are guest paths. The worker's cached-scan polls stay untraced.
    pub(crate) async fn send(
        &self,
        method: Method,
        key: &str,
        query: &[(&str, &str)],
        headers: HeaderMap,
        body: Vec<u8>,
    ) -> anyhow::Result<Response> {
        if firemage_trace_context::current_identity().is_none() {
            return self.send_untraced(method, key, query, headers, body).await;
        }
        let unit = Unit::new(unit_of(&method, key, query));
        let host = self.grant.url("").ok().and_then(|url| {
            let host = url.host_str()?.to_owned();
            Some(match url.port() {
                Some(port) => format!("{host}:{port}"),
                None => host,
            })
        });
        // A transport error names the request URL, whose path is the object key.
        unit.run_reported(
            async {
                if let Some(host) = &host {
                    note_peer(host, None);
                }
                let response = self
                    .send_untraced(method, key, query, headers, body)
                    .await?;
                // An absent object and a lost precondition are answers the sync engine expects.
                if !matches!(response.status().as_u16(), 304 | 404 | 412) {
                    note_status(response.status().as_u16());
                }
                Ok(response)
            },
            |_| "object storage request failed",
        )
        .await
    }
}
