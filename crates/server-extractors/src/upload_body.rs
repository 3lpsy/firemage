use crate::error::Error;
use axum::{
    body::Body,
    http::{HeaderMap, StatusCode, header},
};
use futures_util::TryStreamExt;

/// A request body as a staged upload. A declared length over `maximum` is refused before any
/// byte is read; an undeclared one is bounded as it streams.
pub fn upload(
    headers: &HeaderMap,
    body: Body,
    maximum: u64,
) -> crate::error::Result<firemage_runtime::Upload> {
    let declared = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    if declared.is_some_and(|length| length > maximum) {
        return Err(Error(
            StatusCode::PAYLOAD_TOO_LARGE,
            firemage_runtime::TooLarge(maximum).to_string(),
        ));
    }
    Ok(firemage_runtime::Upload::stream(
        body.into_data_stream().map_err(std::io::Error::other),
    ))
}
