use crate::Runtime;
use firemage_wire::{Asset, EgressPolicy, RuleAction, TrustConfiguration, VmSpec};

impl Runtime {
    pub(crate) fn ensure_explicit_policy_routes(
        &self,
        policy: &EgressPolicy,
    ) -> anyhow::Result<()> {
        for (index, rule) in policy.http.iter().flat_map(|http| &http.rules).enumerate() {
            if rule.action == RuleAction::Allow {
                anyhow::ensure!(
                    rule.connection.is_some() && rule.upstream.is_none(),
                    "http.rules[{index}].connection must explicitly select Direct or an owned proxy; legacy upstream/default routes require migration"
                );
            }
        }
        for (index, tunnel) in policy.tunnels.iter().enumerate() {
            if matches!(
                tunnel.destination,
                firemage_wire::TunnelDestination::Unix { .. }
            ) {
                continue;
            }
            anyhow::ensure!(
                tunnel.connection.is_some() && tunnel.upstream.is_none(),
                "tunnels[{index}].connection must explicitly select Direct or an owned proxy; legacy upstream/default routes require migration"
            );
        }
        Ok(())
    }
    pub(crate) fn ensure_explicit_vm_sources(&self, spec: &VmSpec) -> anyhow::Result<()> {
        for (field, asset) in spec
            .kernel
            .iter()
            .map(|asset| ("kernel", asset))
            .chain(spec.rootfs.iter().map(|asset| ("rootfs", asset)))
            .chain(spec.initrd.iter().map(|asset| ("initrd", asset)))
            .chain(
                spec.drives
                    .iter()
                    .map(|drive| (drive.id.as_str(), &drive.asset)),
            )
        {
            if matches!(
                asset,
                Asset::Remote {
                    connection: None,
                    ..
                } | Asset::Oci {
                    connection: None,
                    ..
                }
            ) {
                anyhow::bail!(
                    "{field}.connection must explicitly select Direct or an owned proxy; legacy source definitions require migration"
                );
            }
        }
        if let Some(policy) = &spec.egress {
            self.ensure_explicit_policy_routes(policy)?;
        }
        Ok(())
    }
    pub(crate) fn ensure_explicit_trust_route(
        &self,
        configuration: &TrustConfiguration,
    ) -> anyhow::Result<()> {
        if let TrustConfiguration::Ssh {
            connection,
            upstream_proxy_id,
            ..
        } = configuration
        {
            anyhow::ensure!(
                connection.is_some() && upstream_proxy_id.is_none(),
                "SSH trust connection must explicitly select Direct or an owned proxy; upstream_proxy_id requires migration"
            );
        }
        Ok(())
    }
}
