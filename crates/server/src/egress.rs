use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, State},
    http::header,
};

pub async fn ca(
    _identity: Identity,
    State(app): State<App>,
) -> Result<impl axum::response::IntoResponse> {
    Ok((
        [
            (header::CONTENT_TYPE, "application/x-pem-file"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=firemage-ca.pem",
            ),
        ],
        app.runtime.egress().await?.ca_certificate_pem(),
    ))
}
pub async fn status(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<firemage_wire::EgressStatus>> {
    let row = crate::resources::owned_vm(&app, &identity, &id).await?;
    Ok(Json(app.runtime.egress_status(&row.owner_id, &id).await?))
}
