use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, State},
};
use firemage_wire::AttachmentView;

pub async fn list(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<Vec<AttachmentView>>> {
    let row = crate::resources::owned_vm(&app, &identity, &id).await?;
    Ok(Json(app.runtime.attachments(&row.owner_id, &id).await?))
}
