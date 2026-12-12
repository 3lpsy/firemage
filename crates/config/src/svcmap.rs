pub use firemage_wire::ServiceMapHostPolicy;

impl crate::Server {
    /// The effective policy. While a cgroup is required and none is set, workers use
    /// `/sys/fs/cgroup/<jailer_cgroup_parent or firemage>-services`, which Firemage creates.
    pub fn service_map_policy(&self) -> ServiceMapHostPolicy {
        let mut policy = self.service_map_policy.clone().unwrap_or_default();
        let limits = &mut policy.worker_limits;
        if limits.cgroup_parent.is_none() && limits.require_cgroup {
            limits.cgroup_parent = Some(format!(
                "/sys/fs/cgroup/{}-services",
                self.jailer_cgroup_parent.as_deref().unwrap_or("firemage")
            ));
        }
        policy
    }
}
