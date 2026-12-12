use crate::access::{blocking, visible_vm};
use axum::{
    Json,
    extract::{Path, State},
};
use firemage_runtime::Runtime;
use firemage_server_extractors::{Identity, Result};
use firemage_wire_vm_log::VmLogClear;

/// Administrator clear of one VM's log. The clear is the first record of the emptied log and
/// is recorded in activity like every other mutation.
pub async fn clear(
    identity: Identity,
    State(runtime): State<Runtime>,
    Path(id): Path<String>,
) -> Result<Json<VmLogClear>> {
    identity.ensure_admin()?;
    let vm = visible_vm(&runtime, &identity, &id).await?;
    let removed = {
        let (logs, vm) = (runtime.vm_logs().clone(), vm.clone());
        blocking(move || logs.clear(&vm)).await?
    };
    tracing::info!(
        vm = %vm,
        user = %identity.user.id,
        removed,
        "vm log cleared"
    );
    identity.record(&runtime, "vm.logs.clear", &id).await?;
    Ok(Json(VmLogClear { removed }))
}
