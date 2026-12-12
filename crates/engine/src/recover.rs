use crate::Engine;
use firemage_logging::Dedup;
use firemage_runtime::Runtime;
use std::sync::LazyLock;
use tracing::Instrument;

/// Refresh errors per VM, so the 5 s loop logs a failure once and its recovery once.
static FAILURES: LazyLock<Dedup<String>> = LazyLock::new(Dedup::default);

impl Engine {
    /// Reconciles egress listeners and network captures for VMs that survived a previous process.
    pub async fn recover_egress(&self) -> anyhow::Result<()> {
        self.runtime.recover_egress().await?;
        self.runtime.netmon().recover_captures().await?;
        self.runtime.recover_services().await?;
        self.runtime.hardware().recover_hardware().await
    }
    /// One refresh pass over every VM, each under its own lock.
    pub async fn refresh_all(&self) {
        refresh_all(&self.runtime).await
    }
}

/// Refreshes every VM record from its VMM; errors are per VM and never abort the pass.
pub async fn refresh_all(runtime: &Runtime) {
    refresh_pass(runtime, true).await
}

/// Background pass: skips VMs held by another operation so one long action stalls no others.
pub async fn refresh_idle(runtime: &Runtime) {
    refresh_pass(runtime, false).await
}

async fn refresh_pass(runtime: &Runtime, wait: bool) {
    let Ok(permit) = runtime.admit_operation() else {
        return;
    };
    permit.scope(refresh_admitted(runtime, wait)).await;
}

async fn refresh_admitted(runtime: &Runtime, wait: bool) {
    let rows = match firemage_queries::vms(&runtime.db, None).await {
        Ok(rows) => {
            if FAILURES.is_cleared(&String::new()) {
                tracing::info!("vm list recovered");
            }
            rows
        }
        Err(error) => {
            let text = format!("{error:#}");
            if FAILURES.is_new(&String::new(), &text) {
                tracing::warn!(error = %text, "vm list for refresh failed");
            }
            return;
        }
    };
    for row in rows {
        // No `log_source`: refresh touches mounts, networks and egress, so each event keeps
        // the source its module implies.
        let span = tracing::info_span!("vm", vm = %row.id);
        refresh_row(runtime, &row.owner_id, &row.id, wait)
            .instrument(span)
            .await;
    }
}

/// Refreshes VM `id` and repairs a proven network quarantine; failures log once per change.
async fn refresh_row(runtime: &Runtime, owner: &str, id: &str, wait: bool) {
    let guard = if wait {
        runtime.lock(id).await
    } else {
        match runtime.try_lock(id).await {
            Some(guard) => guard,
            None => return,
        }
    };
    let started = std::time::SystemTime::now();
    let mut is_changed = false;
    let refreshed = match firemage_queries::vm(&runtime.db, owner, id).await {
        Ok(current) => {
            let before = (current.state.clone(), current.error.clone());
            let observed = runtime.refresh_observed(current).await;
            is_changed = observed
                .as_ref()
                .is_ok_and(|row| (&row.state, &row.error) != (&before.0, &before.1));
            observed.map(drop)
        }
        Err(error) => Err(error),
    };
    let key = id.to_owned();
    // A pass that changed the VM, or first failed to, is worth a span; an idle tick is not.
    let failure = refreshed.as_ref().err().map(|error| format!("{error:#}"));
    let is_new_failure = failure
        .as_ref()
        .is_some_and(|text| FAILURES.is_new(&key, text));
    if is_changed || is_new_failure {
        firemage_trace_context::Unit::new(firemage_trace_context::Operation::VmReconcile)
            .with_vm(id)
            .record(started, is_new_failure);
    }
    // The quarantine repair takes the catalog locks, which order before the VM lock.
    drop(guard);
    if let Err(error) = runtime.heal_proven_quarantine(owner, id).await {
        tracing::warn!(vm = %id, error = %format_args!("{error:#}"), "vm network quarantine repair failed");
    }
    match failure {
        None if FAILURES.is_cleared(&key) => {
            tracing::info!(vm = %id, "vm refresh recovered");
        }
        None => {}
        Some(text) if is_new_failure => {
            tracing::warn!(vm = %id, error = %text, "vm refresh failed");
        }
        Some(_) => {}
    }
}
