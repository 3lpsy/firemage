use crate::{App, error::Result, identity::Identity};
use axum::{
    Json,
    extract::{Query, State},
};
use firemage_wire::*;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Filter {
    page: u64,
    per_page: u64,
    search: String,
    purpose: Option<IdentityPurpose>,
    kind: Option<String>,
    identity_id: Option<String>,
    vm_id: Option<String>,
    outcome: Option<String>,
}

impl Default for Filter {
    fn default() -> Self {
        Self {
            page: 1,
            per_page: 10,
            search: String::new(),
            purpose: None,
            kind: None,
            identity_id: None,
            vm_id: None,
            outcome: None,
        }
    }
}

impl Filter {
    fn page(&self) -> anyhow::Result<PageQuery> {
        let query = PageQuery {
            page: self.page,
            per_page: self.per_page,
            search: self.search.clone(),
            refresh: false,
        };
        query.validate()?;
        Ok(query)
    }
}

pub async fn identities(
    identity: Identity,
    State(app): State<App>,
    Query(filter): Query<Filter>,
) -> Result<Json<Page<ManagedIdentity>>> {
    let query = filter.page()?;
    Ok(Json(
        app.runtime
            .managed_identity_page(&identity.user.id, &query, filter.purpose)
            .await?,
    ))
}

pub async fn trust(
    identity: Identity,
    State(app): State<App>,
    Query(filter): Query<Filter>,
) -> Result<Json<Page<ServerTrust>>> {
    let query = filter.page()?;
    crate::ensure!(
        filter
            .kind
            .as_deref()
            .is_none_or(|kind| matches!(kind, "ssh" | "tls")),
        "trust kind must be ssh or tls"
    );
    Ok(Json(
        app.runtime
            .server_trust_page(&identity.user.id, &query, filter.kind.as_deref())
            .await?,
    ))
}

pub async fn events(
    identity: Identity,
    State(app): State<App>,
    Query(filter): Query<Filter>,
) -> Result<Json<Page<IdentityEvent>>> {
    let query = filter.page()?;
    for id in [&filter.identity_id, &filter.vm_id].into_iter().flatten() {
        ensure_identity_id(id)?;
    }
    if let Some(outcome) = &filter.outcome {
        ensure_identity_text(outcome, 64, "event outcome")?;
    }
    Ok(Json(
        app.runtime
            .managed_identity_events(
                &identity.user.id,
                &query,
                filter.identity_id.as_deref(),
                filter.vm_id.as_deref(),
                filter.outcome.as_deref(),
            )
            .await?,
    ))
}

pub async fn secrets(
    identity: Identity,
    State(app): State<App>,
    Query(query): Query<PageQuery>,
) -> Result<Json<Page<SecretMetadata>>> {
    identity.ensure_admin()?;
    query.validate()?;
    let rows = app.runtime.secrets().await?.list(&identity.user.id).await?;
    Ok(Json(select(rows, &query, |row| &row.name)))
}

pub async fn proxies(
    identity: Identity,
    State(app): State<App>,
    Query(query): Query<PageQuery>,
) -> Result<Json<Page<CatalogUpstreamProxy>>> {
    query.validate()?;
    let rows = app.runtime.catalog_proxies(identity.owner_scope()).await?;
    Ok(Json(select(rows, &query, |row| &row.input.alias)))
}

fn select<T>(mut rows: Vec<T>, query: &PageQuery, name: impl Fn(&T) -> &str) -> Page<T> {
    let resource_total = rows.len() as u64;
    let search = query.search.to_lowercase();
    rows.retain(|row| name(row).to_lowercase().contains(&search));
    rows.sort_by(|left, right| name(left).cmp(name(right)));
    let total = rows.len() as u64;
    let items = rows
        .into_iter()
        .skip(query.offset(total) as usize)
        .take(query.per_page as usize)
        .collect();
    Page::new(items, total, resource_total, query)
}
