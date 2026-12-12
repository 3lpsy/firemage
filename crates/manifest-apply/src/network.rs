use crate::{
    error::{Failure, at},
    spec::is_same,
};
use firemage_runtime::Runtime;
use firemage_wire::{AppliedAction, AppliedResource, ManifestApplied, ManifestDocument};

/// Networks are upserted by name inside the owner's library; an identical definition is
/// left alone so a referenced network never trips the in-use rule on a re-apply.
pub(crate) async fn networks(
    runtime: &Runtime,
    owner: &str,
    document: &ManifestDocument,
    applied: &mut ManifestApplied,
    mode: crate::Mode<'_>,
) -> Result<(), Failure> {
    for spec in &document.networks {
        let key = spec.name.as_str();
        let (id, action) = match firemage_queries::network_by_name(&runtime.db, owner, key).await {
            Ok(row) => {
                if is_same(&row.spec, spec) {
                    (row.id, AppliedAction::Unchanged)
                } else if mode.is_plan() {
                    (row.id, AppliedAction::Updated)
                } else {
                    runtime
                        .update_network(owner, key, spec.clone())
                        .await
                        .map_err(at(key))?;
                    (row.id, AppliedAction::Updated)
                }
            }
            Err(error) if error.is::<firemage_queries::NotFound>() && mode.is_plan() => {
                applied
                    .networks
                    .push(AppliedResource::new(key, None, AppliedAction::Created));
                continue;
            }
            Err(error) if error.is::<firemage_queries::NotFound>() => {
                let network = runtime
                    .create_network(owner, spec.clone())
                    .await
                    .map_err(at(key))?;
                (network.id, AppliedAction::Created)
            }
            Err(error) => return Err(at(key)(error)),
        };
        applied
            .networks
            .push(AppliedResource::new(key, Some(id), action));
    }
    Ok(())
}
