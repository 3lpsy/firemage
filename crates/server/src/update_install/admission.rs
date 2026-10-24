use crate::App;
use axum::{
    extract::{Request, State},
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
};
use futures_util::StreamExt;

pub(crate) async fn admit(State(app): State<App>, request: Request, next: Next) -> Response {
    if matches!(
        request.uri().path(),
        "/v1/host/updates/install" | "/v1/host/updates/status"
    ) {
        return next.run(request).await;
    }
    match app.runtime.admit_operation() {
        Ok(permit) => {
            let response = permit.scope(next.run(request)).await;
            let (parts, body) = response.into_parts();
            let stream = body
                .into_data_stream()
                .take_until(app.updates.token().cancelled_owned());
            Response::from_parts(parts, axum::body::Body::from_stream(stream))
        }
        Err(error) => {
            crate::error::Error(StatusCode::SERVICE_UNAVAILABLE, error.to_string()).into_response()
        }
    }
}
