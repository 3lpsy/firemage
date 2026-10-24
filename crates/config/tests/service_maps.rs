use firemage_config::Config;

fn parent(toml: &str) -> Option<String> {
    let config: Config = toml::from_str(toml).unwrap();
    config
        .server
        .service_map_policy()
        .worker_limits
        .cgroup_parent
}

#[test]
fn worker_cgroup_parent_defaults_beside_the_jailer_parent_unless_set_or_optional() {
    assert_eq!(
        parent("[server]\n").as_deref(),
        Some("/sys/fs/cgroup/firemage-services")
    );
    assert_eq!(
        parent("[server]\njailer_cgroup_parent = \"vm\"\n").as_deref(),
        Some("/sys/fs/cgroup/vm-services")
    );
    let explicit =
        "[server.service_map_policy.worker_limits]\ncgroup_parent = \"/sys/fs/cgroup/own\"\n";
    assert_eq!(parent(explicit).as_deref(), Some("/sys/fs/cgroup/own"));
    let optional = "[server.service_map_policy.worker_limits]\nrequire_cgroup = false\n";
    assert_eq!(parent(optional), None);
}
