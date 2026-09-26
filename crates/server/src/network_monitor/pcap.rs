use crate::{App, error::Result, identity::Identity};
use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderValue, StatusCode, header},
    response::Response,
};
use std::io::Read;

/// Both ring halves under one pcap header, streamed from a blocking reader.
pub async fn pcap(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Query(query): Query<super::RunQuery>,
) -> Result<Response> {
    let run = crate::runs::run_param(&query.run)?;
    let owner = crate::resources::owned_vm(&app, &identity, &id)
        .await?
        .owner_id;
    let Some(mut merged) = app.runtime.network_pcap(&owner, &id, run).await? else {
        return Err(crate::error::Error(
            StatusCode::NOT_FOUND,
            "no packet capture for this scope".into(),
        ));
    };
    let (tx, rx) = tokio::sync::mpsc::channel::<std::io::Result<Vec<u8>>>(4);
    tokio::task::spawn_blocking(move || {
        let mut buffer = vec![0u8; 256 * 1024];
        loop {
            match merged.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    if tx.blocking_send(Ok(buffer[..n].to_vec())).is_err() {
                        break;
                    }
                }
                Err(error) => {
                    let _ = tx.blocking_send(Err(error));
                    break;
                }
            }
        }
    });
    let stream = tokio_stream::wrappers::ReceiverStream::new(rx);
    let mut response = Response::new(Body::from_stream(stream));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/vnd.tcpdump.pcap"),
    );
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"network-{id}.pcap\""))
            .map_err(anyhow::Error::from)?,
    );
    Ok(response)
}
