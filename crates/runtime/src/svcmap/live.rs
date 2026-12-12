use crate::Runtime;
use firemage_wire::VmSpec;

impl Runtime {
    /// Drain removed bindings before guest-dependent stages can fail; additions wait for apply.
    pub(crate) async fn services_revoke_removed(&self, vm: &str, spec: &VmSpec) {
        let ids = self
            .services
            .maps
            .lock()
            .await
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        for id in ids {
            let _configuration = self.lock(&format!("service-map:{id}")).await;
            let Some(session) = self
                .services
                .maps
                .lock()
                .await
                .get(&id)
                .map(|map| map.session.clone())
            else {
                continue;
            };
            session.revoke_removed_services(vm, spec).await;
        }
    }
}
