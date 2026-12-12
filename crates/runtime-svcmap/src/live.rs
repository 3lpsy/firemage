use firemage_wire::VmSpec;

impl crate::Session {
    pub async fn revoke_removed_services(&self, vm: &str, spec: &VmSpec) {
        let targets = {
            let Ok(current) = self.lock_state(&self.targets) else {
                return;
            };
            current
                .iter()
                .filter(|(route, target)| {
                    target.vm_id != vm
                        || spec.services.iter().any(|binding| {
                            binding.service_map_id == self.id && &binding.route_id == *route
                        })
                })
                .map(|(route, target)| (route.clone(), target.clone()))
                .collect()
        };
        self.replace_targets(targets).await;
    }
}
