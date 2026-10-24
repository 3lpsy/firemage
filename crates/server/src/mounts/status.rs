use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Path, State},
};

pub async fn status(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    Ok(Json(
        serde_json::to_value(
            app.runtime
                .mount_worker_status(&identity.user.id, &id)
                .await?,
        )
        .map_err(anyhow::Error::from)?,
    ))
}
