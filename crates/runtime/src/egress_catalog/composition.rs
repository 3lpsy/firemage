use crate::Runtime;
use firemage_wire::{
    EgressPolicy, PolicyRevision, RuleAction, SocksListener, SocksTransport, UpstreamProxy, VmSpec,
};

impl Runtime {
    /// Resolve one complete ordered generation, with a proposed catalog edit visible only here.
    pub(crate) async fn compose_egress(
        &self,
        owner: &str,
        spec: &VmSpec,
        proposed: Option<&firemage_orm::egress_policies::Model>,
        proxy: Option<(&str, &UpstreamProxy)>,
        resolve: bool,
    ) -> anyhow::Result<Option<EgressPolicy>> {
        spec.egress_policies
            .ensure_valid(firemage_wire::ensure_asset_id)?;
        if spec.egress_policies.is_empty() {
            let mut policy = spec.egress.clone();
            if resolve && let Some(policy) = &mut policy {
                self.resolve_policy_routes(owner, policy, proxy).await?;
            }
            if let Some(policy) = &mut policy {
                configure_socks_listener(policy, spec);
                policy.validate()?;
            }
            return Ok(policy);
        }
        firemage_errors::ensure_valid!(
            spec.egress.is_none(),
            "choose catalog policies or inline egress, not both"
        );
        let mut parts = Vec::new();
        for id in spec.egress_policies.iter() {
            let current = firemage_queries::egress_policy(&self.db, owner, id).await?;
            let row = proposed.filter(|row| row.id == *id).unwrap_or(&current);
            let mut policy: EgressPolicy = serde_json::from_str(&row.spec)?;
            if resolve {
                self.resolve_policy_routes(owner, &mut policy, proxy)
                    .await?;
            }
            parts.push((
                PolicyRevision {
                    id: row.id.clone(),
                    revision: u64::try_from(row.revision)?,
                },
                policy,
            ));
        }
        let mut policy = firemage_wire::compose_policies(parts, spec.egress_http_port)?;
        configure_socks_listener(&mut policy, spec);
        policy.validate()?;
        Ok(Some(policy))
    }
}

// Policy allow rules select transports; older VM settings retain their port and budgets.
fn configure_socks_listener(policy: &mut EgressPolicy, spec: &VmSpec) {
    let allows = |transport| {
        policy
            .socks
            .iter()
            .any(|rule| rule.action == RuleAction::Allow && rule.transport == transport)
    };
    let tcp = allows(SocksTransport::Tcp);
    let udp = allows(SocksTransport::Udp);
    policy.socks_listener = (tcp || udp).then(|| SocksListener {
        tcp,
        udp,
        ..spec
            .socks_listener
            .clone()
            .unwrap_or_else(|| SocksListener {
                port: 1080,
                ..Default::default()
            })
    });
}
