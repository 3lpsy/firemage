use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Query, State},
};
use firemage_wire::{FileAsset, Kernel, Page, PageQuery, VmPage};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VmPageQuery {
    page: u64,
    per_page: u64,
    search: String,
    refresh: bool,
    state: String,
    kind: String,
}
impl Default for VmPageQuery {
    fn default() -> Self {
        let page = PageQuery::default();
        Self {
            page: page.page,
            per_page: page.per_page,
            search: page.search,
            refresh: page.refresh,
            state: String::new(),
            kind: String::new(),
        }
    }
}
pub async fn vms(
    identity: Identity,
    State(app): State<App>,
    Query(query): Query<VmPageQuery>,
) -> Result<Json<VmPage>> {
    let owner = if identity.user.admin {
        None
    } else {
        Some(identity.user.id.as_str())
    };
    let (page, summary) = firemage_queries::vm_page_with_stops(
        &app.runtime.db,
        owner,
        &PageQuery {
            page: query.page,
            per_page: query.per_page,
            search: query.search,
            refresh: query.refresh,
        },
        &query.state,
        &query.kind,
        &app.runtime.pending_stop_ids()?,
    )
    .await?;
    let items = page
        .items
        .into_iter()
        .map(|row| app.runtime.view_current(row))
        .collect::<anyhow::Result<_>>()?;
    Ok(Json(VmPage {
        records: Page {
            items,
            total: page.total,
            resource_total: page.resource_total,
            page: page.page,
            per_page: page.per_page,
        },
        summary,
    }))
}
pub async fn assets(
    identity: Identity,
    State(app): State<App>,
    Query(query): Query<PageQuery>,
) -> Result<Json<Page<FileAsset>>> {
    Ok(Json(
        app.runtime
            .assets()
            .file_assets_page(&identity.user.id, &query)
            .await?,
    ))
}
pub async fn kernels(
    _identity: Identity,
    State(app): State<App>,
    Query(query): Query<PageQuery>,
) -> Result<Json<Page<Kernel>>> {
    Ok(Json(app.runtime.kernels_page(&query).await?))
}

pub async fn activity(
    identity: Identity,
    State(app): State<App>,
    Query(query): Query<PageQuery>,
) -> Result<Json<Page<firemage_wire::ActivityEntry>>> {
    Ok(Json(
        firemage_queries::activity_page(&app.runtime.db, identity.owner_scope(), &query).await?,
    ))
}
