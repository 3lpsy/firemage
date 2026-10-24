use crate::Runtime;
use anyhow::{Context, Result, ensure};
use firemage_wire::VmSpec;

impl Runtime {
    pub(super) async fn ensure_raw_vm_current(&self, vm: &firemage_orm::vms::Model) -> Result<()> {
        let current = firemage_queries::vm(&self.db, &vm.owner_id, &vm.id).await?;
        ensure!(
            current.state == "running"
                && current.pid == vm.pid
                && current.process_start == vm.process_start,
            "raw USB VM boot or owner changed"
        );
        let (pid, start) = vm
            .pid
            .zip(vm.process_start.as_deref())
            .context("raw USB VM process is unverified")?;
        ensure!(
            crate::process::is_alive(pid, start),
            "raw USB VM process exited"
        );
        let actual = crate::process::from_socket(&vm.socket).await?;
        ensure!(
            actual.0 == pid && actual.1 == start,
            "raw USB VM process identity changed"
        );
        let spec: VmSpec = serde_json::from_str(&vm.spec)?;
        ensure!(
            spec.socket.is_none() && spec.security.mode != firemage_wire::IsolationMode::External,
            "raw USB requires a managed VM"
        );
        Ok(())
    }
}
