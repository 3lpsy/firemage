use firemage_runtime::Runtime;
use firemage_server_extractors::Identity;
use firemage_wire_vm_log::VmId;

/// The log id of a VM `identity` may see: its owner or an administrator. A stopped VM
/// qualifies; only the database row decides, never the running process.
pub(crate) async fn visible_vm(
    runtime: &Runtime,
    identity: &Identity,
    id: &str,
) -> anyhow::Result<VmId> {
    let row = firemage_server_extractors::owned_vm(runtime, identity, id).await?;
    VmId::parse(&row.id).ok_or_else(|| anyhow::anyhow!("VM id is not a log id"))
}

/// Runs a blocking store call off the async workers.
pub(crate) async fn blocking<T: Send + 'static>(
    call: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> anyhow::Result<T> {
    Ok(tokio::task::spawn_blocking(call).await??)
}
