use crate::error::Error;
use axum::{
    extract::{FromRequest, Request},
    http::{StatusCode, header},
};
use serde::de::DeserializeOwned;
use zeroize::Zeroizing;

// Never echo a serde rejection that might contain key material or a passphrase.
pub struct SensitiveJson<T>(pub T);

impl<T, S> FromRequest<S> for SensitiveJson<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = Error;

    async fn from_request(request: Request, _: &S) -> Result<Self, Error> {
        let is_json = request
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| {
                value
                    .split(';')
                    .next()
                    .is_some_and(|value| value.trim() == "application/json")
            });
        if !is_json {
            return Err(Error(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "expected application/json".into(),
            ));
        }
        let mut body = request.into_body();
        let mut bytes = Zeroizing::new(Vec::new());
        use http_body_util::BodyExt;
        while let Some(frame) = body.frame().await {
            let frame = frame.map_err(|_| {
                Error(
                    StatusCode::BAD_REQUEST,
                    "could not read credential request".into(),
                )
            })?;
            if let Ok(data) = frame.into_data() {
                if bytes.len().saturating_add(data.len()) > 4 * 1024 * 1024 {
                    return Err(Error(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        "credential request exceeds 4 MiB".into(),
                    ));
                }
                bytes.extend_from_slice(&data);
            }
        }
        serde_json::from_slice(&bytes).map(Self).map_err(|_| {
            Error(
                StatusCode::BAD_REQUEST,
                "invalid credential request; check the fields and material format".into(),
            )
        })
    }
}
