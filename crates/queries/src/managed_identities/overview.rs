use firemage_orm::{
    managed_identity_bindings as bindings, managed_identity_events as events,
    managed_identity_revisions as revisions,
};
use firemage_wire::IdentityRevision;
use sea_orm::{ConnectionTrait, FromQueryResult, QuerySelect, prelude::*};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct IdentityOverview {
    pub revisions: BTreeMap<(String, i64), IdentityRevision>,
    pub fingerprints: BTreeMap<String, Vec<(String, String)>>,
    pub vms: BTreeMap<String, BTreeSet<String>>,
    pub last_used: BTreeMap<String, i64>,
}

#[derive(FromQueryResult)]
struct LastUse {
    identity_id: String,
    last_used: i64,
}

// Fetch metadata once per catalog response, independently of its page size.
pub async fn identity_overview(
    db: &impl ConnectionTrait,
    owner: &str,
) -> anyhow::Result<IdentityOverview> {
    firemage_wire::ensure_asset_id(owner)?;
    let mut result = IdentityOverview::default();
    for row in revisions::Entity::find()
        .filter(revisions::Column::OwnerId.eq(owner))
        .filter(revisions::Column::Revoked.eq(false))
        .all(db)
        .await?
    {
        result.revisions.insert(
            (row.identity_id, row.revision),
            serde_json::from_str(&row.metadata)?,
        );
    }
    for row in super::managed_identities(db, owner).await? {
        if let Some(revision) = result.revisions.get(&(row.id.clone(), row.active_revision)) {
            result
                .fingerprints
                .entry(if revision.public_key_digest.is_empty() {
                    revision.fingerprint.clone()
                } else {
                    revision.public_key_digest.clone()
                })
                .or_default()
                .push((row.id, row.alias));
        }
    }
    for row in owner_identity_bindings(db, owner).await? {
        result
            .vms
            .entry(row.identity_id)
            .or_default()
            .insert(row.vm_id);
    }
    for row in events::Entity::find()
        .select_only()
        .column(events::Column::IdentityId)
        .column_as(events::Column::CreatedAt.max(), "last_used")
        .filter(events::Column::OwnerId.eq(owner))
        .filter(events::Column::Outcome.eq("allowed"))
        .filter(events::Column::IdentityId.is_not_null())
        .group_by(events::Column::IdentityId)
        .into_model::<LastUse>()
        .all(db)
        .await?
    {
        result.last_used.insert(row.identity_id, row.last_used);
    }
    Ok(result)
}

pub async fn owner_identity_bindings(
    db: &impl ConnectionTrait,
    owner: &str,
) -> anyhow::Result<Vec<bindings::Model>> {
    firemage_wire::ensure_asset_id(owner)?;
    Ok(bindings::Entity::find()
        .filter(bindings::Column::OwnerId.eq(owner))
        .all(db)
        .await?)
}
