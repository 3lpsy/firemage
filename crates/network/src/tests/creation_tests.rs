use super::*;
use std::os::unix::fs::PermissionsExt;

// A private fake tool records a foreign interface appearing precisely when add fails.
const TOOL: &str = r#"#!/usr/bin/python3
import json, pathlib, sys
root = pathlib.Path(__file__).parent
args = sys.argv[1:]
with (root / 'commands').open('a') as log:
    log.write(json.dumps([pathlib.Path(__file__).name, *args]) + '\n')
foreign = root / 'foreign-tap'
if pathlib.Path(__file__).name == 'nft':
    assert args == ['-j', 'list', 'ruleset'], args
    print('{"nftables":[]}')
elif args[:2] == ['tuntap', 'add']:
    foreign.write_text('operator-created-empty-tap')
    print('RTNETLINK answers: File exists', file=sys.stderr)
    sys.exit(2)
elif args[:2] == ['link', 'delete']:
    foreign.unlink()
elif args[-2:] == ['link', 'show'] and foreign.exists():
    print(json.dumps([{'ifname':'fm0123456789','ifindex':17,'flags':[],
      'linkinfo':{'info_kind':'tun','info_data':{'type':'tap'}}}]))
else:
    print('[]')
"#;

#[tokio::test]
async fn failed_add_preserves_the_unlabelled_foreign_empty_tap() {
    let directory = tempfile::tempdir().unwrap();
    for name in ["ip", "nft"] {
        let path = directory.path().join(name);
        std::fs::write(&path, TOOL).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let routing = RoutingContext::new(directory.path(), 61822, 100).unwrap();
    let network: NetworkSpec = serde_json::from_value(serde_json::json!({
        "name":"creation-proof","subnet":"198.18.10.0/24","gateway":"198.18.10.1",
        "policy":{"mode":"firemage-only"}}))
    .unwrap();
    let attachment: NetworkAttachment = serde_json::from_value(serde_json::json!({
        "network":"creation-proof","address":"198.18.10.2","mac":"02:00:00:00:00:02"}))
    .unwrap();
    let update = RulesReplacement {
        routing,
        id: "01234567-89ab-cdef-0123-456789abcdef".into(),
        network,
        attachment,
        ports: vec![3128],
        monitor: None,
    };
    let mut mutation = Mutation::fixture_with_tools(directory.path());
    let error = create_locked(&mut mutation, update, None, "02:01:23:45:67:89")
        .await
        .unwrap_err();
    assert!(error.to_string().contains("ambiguous") && error.to_string().contains("retained"));
    assert_eq!(
        std::fs::read_to_string(directory.path().join("foreign-tap")).unwrap(),
        "operator-created-empty-tap"
    );
    let commands = std::fs::read_to_string(directory.path().join("commands")).unwrap();
    assert!(!commands.lines().any(|line| {
        serde_json::from_str::<Vec<String>>(line)
            .unwrap()
            .windows(2)
            .any(|words| words == ["link", "delete"])
    }));
}
