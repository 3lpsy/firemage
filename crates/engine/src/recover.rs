use crate::Engine;
use firemage_logging::Dedup;
use firemage_runtime::Runtime;
use std::sync::LazyLock;

/// Refresh errors per VM, so the 5 s loop logs a failure once and its recovery once.
static FAILURES: LazyLock<Dedup<String>> = LazyLock::new(Dedup::default);

impl Engine {
    /// Reconciles egress listeners and network captures for VMs that survived a previous process.
    pub async fn recover_egress(&self) -> anyhow::Result<()> {
        self.runtime.recover_egress().await?;
        self.runtime.recover_captures().await?;
        self.runtime.recover_services().await?;
        self.runtime.recover_hardware().await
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
        let _guard = if wait {
            runtime.lock(&row.id).await
        } else {
            match runtime.try_lock(&row.id).await {
                Some(guard) => guard,
                None => continue,
            }
        };
        let refreshed = match firemage_queries::vm(&runtime.db, &row.owner_id, &row.id).await {
            Ok(current) => runtime.refresh_observed(current).await.map(drop),
            Err(error) => Err(error),
        };
        match refreshed {
            Ok(()) if FAILURES.is_cleared(&row.id) => {
                tracing::info!(vm = %row.id, "vm refresh recovered");
            }
            Ok(()) => {}
            Err(error) => {
                let text = format!("{error:#}");
                if FAILURES.is_new(&row.id, &text) {
                    tracing::warn!(vm = %row.id, error = %text, "vm refresh failed");
                }
            }
        }
    }
}
