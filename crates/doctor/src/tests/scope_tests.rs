use crate::Scope;
use firemage_config::Server;
use firemage_wire::VmSpec;
use serde_json::json;

fn spec(value: serde_json::Value) -> VmSpec {
    serde_json::from_value(value).unwrap()
}

#[test]
fn scope_follows_the_specs() {
    let trusted = Scope::from_specs([&spec(
        json!({"name":"a","security":{"mode":"trusted"},"rootfs":{"kind":"local","path":"/srv/disk.ext4"}}),
    )]);
    assert_eq!(
        trusted,
        Scope {
            trusted: true,
            managed: true,
            local: true,
            ..Default::default()
        }
    );
    let jailed_net = Scope::from_specs([&spec(
        json!({"name":"b","network":{"network":"n","address":"10.0.0.2","mac":"02:00:00:00:00:01"},"egress_policy":"00000000-0000-4000-8000-000000000001"}),
    )]);
    assert!(jailed_net.jailed && jailed_net.network && jailed_net.egress && !jailed_net.local);
    assert_eq!(jailed_net.jail_file_size_mib, None);
    // The smallest explicit jail file limit is the one checked against the serial cap.
    let tight = Scope::from_specs([
        &spec(json!({"name":"c","security":{"file_size_mib":4096}})),
        &spec(json!({"name":"d","security":{"file_size_mib":64}})),
    ]);
    assert_eq!(tight.jail_file_size_mib, Some(64));
    // Custom VMM arguments make the host scope trusted-only.
    let custom = Server {
        firecracker_args: Some(vec!["stub.py".into()]),
        ..Default::default()
    };
    assert!(!Scope::host(&custom).jailed && Scope::host(&Server::default()).jailed);
}
