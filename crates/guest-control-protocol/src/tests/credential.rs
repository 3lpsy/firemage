use crate::*;

#[test]
fn credential_projection_rejects_shared_configuration_collision() {
    let projection = CredentialProjection {
        binding: uuid::Uuid::from_u128(1),
        alias: "config".into(),
        user: "agent".into(),
        public_key: String::new(),
        certificate: None,
        known_hosts: String::new(),
        host: None,
        port: 22,
        ssh_transport: None,
        remote_user: None,
        require_host_bound: true,
        configure_git: true,
    };
    let mut projections = CredentialProjections {
        gateway: "10.42.0.1".parse().unwrap(),
        broker_port: 20001,
        bindings: vec![projection],
    };
    assert!(
        projections
            .ensure_valid()
            .unwrap_err()
            .to_string()
            .contains("reserved")
    );
    projections.bindings[0].alias = "git-config".into();
    projections.ensure_valid().unwrap();
}
