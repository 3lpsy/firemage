use firemage_wire_vm_log::VmId;
use std::{collections::HashSet, sync::Arc};

/// Prunes the logs of VMs that no longer exist, then routes every VM event into the store.
/// A failed prune is logged and startup continues.
pub(crate) async fn attach(runtime: &firemage_runtime::Runtime) {
    let logs = runtime.vm_logs().clone();
    match firemage_queries::vms(&runtime.reads, None).await {
        Ok(rows) => {
            let known: HashSet<String> = rows.into_iter().map(|row| row.id).collect();
            let pruning = logs.clone();
            let unit = firemage_trace_context::Unit::new(
                firemage_trace_context::Operation::WorkerLogPrune,
            )
            .with_items(known.len());
            let prune = tokio::task::spawn_blocking(move || {
                pruning.retain(|vm: &VmId| known.contains(vm.as_str()))
            });
            let pruned = unit.run(prune).await;
            match pruned {
                Ok(Ok(0)) => {}
                Ok(Ok(count)) => tracing::info!(count, "removed logs of deleted vms"),
                Ok(Err(error)) => tracing::warn!(%error, "cannot prune vm logs"),
                Err(error) => tracing::warn!(%error, "cannot prune vm logs"),
            }
        }
        Err(error) => {
            tracing::warn!(error = %format_args!("{error:#}"), "cannot list vms to prune vm logs")
        }
    }
    firemage_vm_log_layer::attach(Arc::new(logs));
}
