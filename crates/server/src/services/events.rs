use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    body::Body,
    extract::{Path, Query, State},
    http::header,
    response::Response,
};
use firemage_wire::{ServiceEventFilter, ServiceEventPage};

pub async fn list(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Query(filter): Query<ServiceEventFilter>,
) -> Result<Json<ServiceEventPage>> {
    filter.ensure_valid()?;
    Ok(Json(
        app.runtime
            .service_events(&identity.user.id, &id, &filter)
            .await?,
    ))
}

pub async fn vm_list(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Query(filter): Query<ServiceEventFilter>,
) -> Result<Json<ServiceEventPage>> {
    filter.ensure_valid()?;
    let vm = crate::resources::owned_vm(&app, &identity, &id).await?;
    Ok(Json(
        app.runtime
            .vm_service_events(&vm.owner_id, &id, &filter)
            .await?,
    ))
}

pub async fn clear(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    identity.ensure_admin()?;
    let deleted = app
        .runtime
        .clear_service_events(&identity.user.id, &id)
        .await?;
    app.record(&identity, "service-map.events.clear", &id)
        .await?;
    Ok(Json(serde_json::json!({"deleted": deleted})))
}

/// Streams owner-scoped metadata in bounded pages; errors terminate the download.
pub async fn export(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Query(filter): Query<ServiceEventFilter>,
) -> Result<Response> {
    export_for(app, identity.user.id, id, filter, false).await
}

pub async fn vm_export(
    identity: Identity,
    State(app): State<App>,
    Path(id): Path<String>,
    Query(filter): Query<ServiceEventFilter>,
) -> Result<Response> {
    let vm = crate::resources::owned_vm(&app, &identity, &id).await?;
    export_for(app, vm.owner_id, id, filter, true).await
}

async fn export_for(
    app: App,
    owner: String,
    id: String,
    mut filter: ServiceEventFilter,
    vm: bool,
) -> Result<Response> {
    filter.ensure_valid()?;
    filter.limit = Some(500);
    let page = if vm {
        app.runtime.vm_service_events(&owner, &id, &filter).await?
    } else {
        app.runtime.service_events(&owner, &id, &filter).await?
    };
    let stream = futures_util::stream::try_unfold(
        (Some(page), filter, app.runtime, owner, id, vm),
        |(page, mut filter, runtime, owner, id, vm)| async move {
            let Some(page) = page else {
                return Ok::<_, std::io::Error>(None);
            };
            let mut bytes = Vec::new();
            for event in &page.events {
                serde_json::to_writer(&mut bytes, event).map_err(std::io::Error::other)?;
                bytes.push(b'\n');
            }
            let next = if let Some(cursor) = page.next_cursor {
                if filter.before.is_some_and(|before| cursor >= before) {
                    return Err(std::io::Error::other("invalid service event cursor"));
                }
                filter.before = Some(cursor);
                Some(
                    if vm {
                        runtime.vm_service_events(&owner, &id, &filter).await
                    } else {
                        runtime.service_events(&owner, &id, &filter).await
                    }
                    .map_err(std::io::Error::other)?,
                )
            } else {
                None
            };
            Ok(Some((bytes, (next, filter, runtime, owner, id, vm))))
        },
    );
    Ok(Response::builder()
        .header(header::CONTENT_TYPE, "application/x-ndjson")
        .header(
            header::CONTENT_DISPOSITION,
            "attachment; filename=service-events.jsonl",
        )
        .body(Body::from_stream(stream))
        .map_err(anyhow::Error::from)?)
}
