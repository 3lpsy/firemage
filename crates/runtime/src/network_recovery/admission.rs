use crate::Runtime;
use anyhow::Context;
use firemage_wire::VmSpec;

/// Requests of the VMM's configuration before an admission counts as unanswered.
pub(super) const NIC_QUERY_ATTEMPTS: u32 = 2;

/// Repeats a request the verified VMM left unanswered and marks the last such failure
/// `Unanswered`. A reply, even an HTTP error, goes back at once for the caller to judge.
pub(super) async fn answered<T, F>(id: &str, mut request: impl FnMut() -> F) -> anyhow::Result<T>
where
    F: Future<Output = anyhow::Result<T>>,
{
    let mut attempt = 1;
    loop {
        let error = match request().await {
            Err(error) if firemage_firecracker::is_transport_failure(&error) => error,
            reply => return reply,
        };
        tracing::warn!(vm = %id, attempt, error = %format_args!("{error:#}"), "vmm NIC query unanswered");
        if attempt == NIC_QUERY_ATTEMPTS {
            return Err(error.context(super::Unanswered));
        }
        attempt += 1;
    }
}

impl Runtime {
    pub(crate) async fn ensure_recovered_network_identity(
        &self,
        row: &firemage_orm::vms::Model,
    ) -> anyhow::Result<()> {
        self.forget_network_receipt(&row.id).await;
        if self.is_egress_recovery_pending(row) {
            return self.ensure_pending_network_repair(row).await;
        }
        let receipt = self.network_receipt(row).await?;
        self.ensure_network_recovery_admission(row, firemage_network::RecoveryAdmission::Active)
            .await?;
        if let Some(receipt) = receipt {
            self.network_receipts
                .lock()
                .await
                .insert(row.id.clone(), super::NetworkReceipt::admitted(receipt));
        }
        Ok(())
    }

    pub(crate) async fn ensure_pending_network_repair(
        &self,
        row: &firemage_orm::vms::Model,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.is_egress_recovery_pending(row),
            "pending network repair has no durable recovery marker"
        );
        self.ensure_network_recovery_admission(
            row,
            firemage_network::RecoveryAdmission::PendingRepair,
        )
        .await
    }

    #[tracing::instrument(name = "vm", skip_all, fields(vm = %row.id, log_source = "network"))]
    async fn ensure_network_recovery_admission(
        &self,
        row: &firemage_orm::vms::Model,
        admission: firemage_network::RecoveryAdmission,
    ) -> anyhow::Result<()> {
        let spec: VmSpec = serde_json::from_str(&row.spec)?;
        if spec.network.is_none()
            || spec.socket.is_some()
            || spec.security.mode == firemage_wire::IsolationMode::External
        {
            return Ok(());
        }
        self.ensure_runtime_network_identity(row, &spec).await?;
        let (pid, start) = row
            .pid
            .zip(row.process_start.as_deref())
            .context("managed network process is unverified")?;
        let actual = firemage_runtime_process::from_socket(&row.socket).await?;
        anyhow::ensure!(
            actual.0 == pid && actual.1 == start && firemage_runtime_process::is_alive(pid, start),
            "managed network process identity changed"
        );
        let fc = firemage_firecracker::Firecracker::new(std::path::Path::new(&row.socket))?;
        let config = || fc.call("GET", "/vm/config", serde_json::Value::Null);
        let actual = answered(&row.id, config).await?;
        let interfaces = actual["network-interfaces"]
            .as_array()
            .context("managed VMM NIC configuration is missing")?;
        let attachment = spec
            .network
            .as_ref()
            .context("missing managed attachment")?;
        let (tap, _) = firemage_network::identifiers(&row.id)?;
        anyhow::ensure!(
            interfaces.len() == 1
                && interfaces[0]["iface_id"] == "eth0"
                && interfaces[0]["host_dev_name"].as_str() == Some(tap.as_str())
                && interfaces[0]["guest_mac"]
                    .as_str()
                    .is_some_and(|mac| attachment
                        .mac()
                        .is_ok_and(|expected| mac.eq_ignore_ascii_case(expected))),
            "managed VMM NIC differs from the owned attachment"
        );
        #[cfg(test)]
        if self.routing_admission_fixture {
            return Ok(());
        }
        let network = self
            .netmon()
            .network_spec(&row.owner_id, attachment)
            .await?;
        let effective = self.network_recovery_spec(row, &spec).await?;
        let ports = self
            .effective_egress(&row.owner_id, &effective)
            .await?
            .map(|policy| policy.ports())
            .unwrap_or_default();
        let monitor = (!effective.monitoring.is_off()).then_some(firemage_network::MonitorRules {
            group: None,
            rate: firemage_netmon::limits::NFLOG_RATE,
        });
        let update = firemage_network::RulesReplacement {
            routing: self.network_routing()?,
            id: row.id.clone(),
            network,
            attachment: attachment.clone(),
            ports,
            monitor,
        };
        firemage_network::recover_routing(&update, &firemage_network::tap_mac(&row.id)?, admission)
            .await?;
        Ok(())
    }

    pub(super) async fn network_recovery_spec(
        &self,
        row: &firemage_orm::vms::Model,
        spec: &VmSpec,
    ) -> anyhow::Result<VmSpec> {
        if !spec.kind().is_job() {
            return Ok(spec.clone());
        }
        let run = firemage_queries::active_run(&self.db, &row.owner_id, &row.id)
            .await?
            .context("managed Job has no active run")?;
        let mut effective = match run.overrides.as_deref() {
            Some(value) => {
                serde_json::from_str::<firemage_wire::RunOverrides>(value)?.apply(spec)?
            }
            None => spec.clone(),
        };
        effective.monitoring = firemage_queries::run_monitoring(&run)?;
        Ok(effective)
    }
}
