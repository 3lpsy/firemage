use super::{Mutation, Phase, RoutingContext, Snapshot, ownership, routes};
use anyhow::Context;

/// Repairs a surviving tagged NIC only after its owning runtime verifies the VMM socket/NIC.
pub async fn recover_orphan(context: &RoutingContext, id: &str) -> anyhow::Result<()> {
    let (context, id) = (context.clone(), id.to_owned());
    tokio::spawn(async move {
        let _guard = crate::services::network_lock().lock().await;
        let mut mutation = Mutation::acquire().await?;
        let snapshot = Snapshot::gather(&mutation).await?;
        let link = ownership::ensure_link(&snapshot, &context, &id, None, true)?;
        let tag = link.tag.clone().context("orphan routing tag is missing")?;
        anyhow::ensure!(
            matches!(tag.phase, Phase::Active | Phase::Creating),
            "owned orphan {} is {:?}; retain it until explicit Stop",
            link.name,
            tag.phase
        );
        let result = async {
            super::gate_locked(&mutation, &context, &id).await?;
            routes::ensure_routes(&mutation, &tag, &link.name, false).await?;
            routes::verify(&mutation, &tag, &link.name, &[], &[]).await?;
            super::open_locked(&mutation, &tag, link.index).await
        }
        .await;
        if let Err(error) = result {
            mutation.begin_rollback();
            let _ = super::suspend_locked(&mutation, &context, &id).await;
            return Err(error);
        }
        Ok(())
    })
    .await?
}

/// Finishes exact empty shared markers, including old tuples after a configured restart.
pub async fn cleanup_shared(context: &RoutingContext) -> anyhow::Result<()> {
    let context = context.clone();
    tokio::spawn(async move {
        let _guard = crate::services::network_lock().lock().await;
        let mutation = Mutation::acquire().await?;
        let snapshot = Snapshot::gather(&mutation).await?;
        for table in &snapshot.tables {
            let Some(comment) = table["comment"].as_str() else {
                continue;
            };
            let fields = comment.split('|').collect::<Vec<_>>();
            if table["family"] != "inet" || fields.len() != 4 || fields[0] != "fmroute1" {
                continue;
            }
            let candidate = RoutingContext {
                table: fields[1].parse()?,
                priority: fields[2].parse()?,
                installation: context.installation,
            };
            anyhow::ensure!(
                !matches!(candidate.table, 0 | 253 | 254 | 255)
                    && (1..=32765).contains(&candidate.priority)
                    && fields[3] == "242"
                    && table["name"] == candidate.marker_name(),
                "invalid shared routing marker"
            );
            routes::release_shared(&mutation, &candidate).await?;
        }
        Ok(())
    })
    .await?
}
