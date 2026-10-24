use firemage_orm::{file_assets, vms};
use sea_orm::{ConnectionTrait, QuerySelect, prelude::*};
use std::collections::HashMap;

/// Count each VM once even when it refers to the same asset in several attachments.
pub async fn file_asset_usage_counts(
    db: &DatabaseConnection,
    owner: &str,
    ids: &[String],
) -> anyhow::Result<HashMap<String, usize>> {
    firemage_wire::ensure_asset_id(owner)?;
    for id in ids {
        firemage_wire::ensure_asset_id(id)?;
    }
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = file_assets::Entity::find()
        .filter(file_assets::Column::OwnerId.eq(owner))
        .filter(file_assets::Column::Id.is_in(ids.iter().cloned()))
        .select_only().column(file_assets::Column::Id)
        .expr_as(Expr::cust("(SELECT COUNT(*) FROM vms WHERE vms.owner_id = file_assets.owner_id AND (json_extract(vms.spec, '$.userdata_asset') = file_assets.id OR EXISTS (SELECT 1 FROM json_each(vms.spec, '$.attachments') AS attachment WHERE json_extract(attachment.value, '$.asset_id') = file_assets.id)))"), "uses")
        .into_tuple::<(String,i64)>().all(db).await?;
    Ok(rows
        .into_iter()
        .map(|(id, count)| (id, count.max(0) as usize))
        .collect())
}

pub async fn kernel_usage_counts(
    db: &DatabaseConnection,
) -> anyhow::Result<HashMap<String, usize>> {
    let rows = vms::Entity::find().select_only()
        .expr_as(Expr::cust("COALESCE(json_extract(spec, '$.kernel.name'), json_extract(spec, '$.kernel.path'))"), "name")
        .expr_as(Expr::cust("COUNT(*)"), "uses")
        .filter(Expr::cust("json_extract(spec, '$.kernel.kind') IN ('kernel', 'local')"))
        .group_by(Expr::cust("COALESCE(json_extract(spec, '$.kernel.name'), json_extract(spec, '$.kernel.path'))"))
        .into_tuple::<(String,i64)>().all(db).await?;
    Ok(rows
        .into_iter()
        .map(|(id, count)| (id, count.max(0) as usize))
        .collect())
}

/// Unicode search uses bounded metadata batches without loading asset contents or VM specs.
pub(crate) async fn matching_asset_ids<C: ConnectionTrait>(
    db: &C,
    owner: &str,
    page: &firemage_wire::PageQuery,
) -> anyhow::Result<(Vec<String>, u64)> {
    use sea_orm::QueryOrder;
    let search = page.search.to_lowercase();
    let offset = (page.page - 1) * page.per_page;
    let mut total = 0;
    let mut batch = 0;
    let mut selected = Vec::new();
    let mut last_page = Vec::new();
    loop {
        let rows = file_assets::Entity::find()
            .filter(file_assets::Column::OwnerId.eq(owner))
            .select_only()
            .column(file_assets::Column::Id)
            .column(file_assets::Column::Alias)
            .column(file_assets::Column::Filename)
            .order_by_asc(file_assets::Column::Alias)
            .order_by_asc(file_assets::Column::Id)
            .offset(batch * 512)
            .limit(512)
            .into_tuple::<(String, String, String)>()
            .all(db)
            .await?;
        let exhausted = rows.len() < 512;
        for (id, alias, filename) in rows {
            if !alias.to_lowercase().contains(&search) && !filename.to_lowercase().contains(&search)
            {
                continue;
            }
            if total % page.per_page == 0 {
                last_page.clear();
            }
            last_page.push(id.clone());
            if (offset..offset + page.per_page).contains(&total) {
                selected.push(id);
            }
            total += 1;
        }
        if exhausted {
            break;
        }
        batch += 1;
    }
    Ok((if offset >= total { last_page } else { selected }, total))
}
