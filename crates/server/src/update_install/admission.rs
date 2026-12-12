use crate::App;
use axum::{
    body::Body,
    extract::{Request, State},
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
};
use futures_util::{StreamExt, stream};
use tokio_util::sync::CancellationToken;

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
            Response::from_parts(parts, until_update(body, app.updates.token()))
        }
        Err(error) => {
            crate::error::Error(StatusCode::SERVICE_UNAVAILABLE, error.to_string()).into_response()
        }
    }
}

// An accepted update fails a body still streaming, so the client sees a broken transfer
// instead of a complete-looking export.
fn until_update(body: Body, token: CancellationToken) -> Body {
    let state = Some((body.into_data_stream(), Box::pin(token.cancelled_owned())));
    Body::from_stream(stream::unfold(state, |state| async move {
        let (mut data, mut stopped) = state?;
        tokio::select! {
            biased;
            _ = &mut stopped => {
                let error = std::io::Error::other("server is updating");
                Some((Err(axum::Error::new(error)), None))
            }
            item = data.next() => item.map(|item| (item, Some((data, stopped)))),
        }
    }))
}

#[cfg(test)]
mod tests;
