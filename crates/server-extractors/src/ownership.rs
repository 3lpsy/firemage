use crate::Identity;

/// The VM `id` when `identity` may act on it: any VM for an administrator, else an owned one.
/// Once allowed, the request span names the VM, so the request lands in that VM's log.
pub async fn owned_vm(
    runtime: &firemage_runtime::Runtime,
    identity: &Identity,
    id: &str,
) -> anyhow::Result<firemage_orm::vms::Model> {
    let row = if identity.user.admin {
        firemage_queries::vm_by_id(&runtime.reads, id).await
    } else {
        firemage_queries::vm(&runtime.reads, &identity.user.id, id).await
    }?;
    firemage_trace_context::note_vm(row.id.as_str());
    Ok(row)
}
