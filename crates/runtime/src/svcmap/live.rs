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

impl super::state::Session {
    pub(super) async fn revoke_removed_services(&self, vm: &str, spec: &VmSpec) {
        let targets = self
            .targets
            .lock()
            .expect("service targets")
            .iter()
            .filter(|(route, target)| {
                target.vm_id != vm
                    || spec.services.iter().any(|binding| {
                        binding.service_map_id == self.id && &binding.route_id == *route
                    })
            })
            .map(|(route, target)| (route.clone(), target.clone()))
            .collect();
        self.replace_targets(targets).await;
    }
}
