use firemage_orm::{managed_identities as identities, managed_server_trust as trust};
use firemage_wire::{IdentityPurpose, Page, PageQuery};
use sea_orm::{Condition, QueryOrder, QuerySelect, prelude::*};

pub async fn managed_identity_page(
    db: &DatabaseConnection,
    owner: &str,
    query: &PageQuery,
    purpose: Option<IdentityPurpose>,
) -> anyhow::Result<Page<identities::Model>> {
    firemage_wire::ensure_identity_id(owner)?;
    query.validate()?;
    let mut select = identities::Entity::find().filter(identities::Column::OwnerId.eq(owner));
    if let Some(purpose) = purpose {
        select = select.filter(identities::Column::Purpose.eq(purpose.as_str()));
    }
    let resource_total = select.clone().count(db).await?;
    if !query.search.is_empty() {
        select = select.filter(
            Condition::any()
                .add(super::literal_contains(
                    identities::Column::Alias,
                    &query.search,
                ))
                .add(super::literal_contains(
                    identities::Column::Description,
                    &query.search,
                )),
        );
    }
    let total = select.clone().count(db).await?;
    let rows = select
        .order_by_asc(identities::Column::Alias)
        .order_by_asc(identities::Column::Id)
        .offset(query.offset(total))
        .limit(query.per_page)
        .all(db)
        .await?;
    Ok(Page::new(rows, total, resource_total, query))
}

pub async fn server_trust_page(
    db: &DatabaseConnection,
    owner: &str,
    query: &PageQuery,
    kind: Option<&str>,
) -> anyhow::Result<Page<trust::Model>> {
    firemage_wire::ensure_identity_id(owner)?;
    query.validate()?;
    let mut select = trust::Entity::find().filter(trust::Column::OwnerId.eq(owner));
    if let Some(kind) = kind {
        firemage_errors::ensure_valid!(
            matches!(kind, "ssh" | "tls"),
            "trust kind must be ssh or tls"
        );
        select = select.filter(Expr::cust_with_values(
            "json_extract(spec, '$.configuration.kind') = ?",
            [kind],
        ));
    }
    let resource_total = select.clone().count(db).await?;
    if !query.search.is_empty() {
        select = select.filter(super::literal_contains(trust::Column::Alias, &query.search));
    }
    let total = select.clone().count(db).await?;
    let rows = select
        .order_by_asc(trust::Column::Alias)
        .order_by_asc(trust::Column::Id)
        .offset(query.offset(total))
        .limit(query.per_page)
        .all(db)
        .await?;
    Ok(Page::new(rows, total, resource_total, query))
}
