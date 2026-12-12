use super::*;

#[tokio::test]
async fn failed_add_preserves_the_unlabelled_foreign_empty_tap() {
    let directory = tempfile::tempdir().unwrap();
    // The fake tools record a foreign interface appearing precisely when add fails.
    firemage_test_support::install_network_tools(directory.path(), "creation");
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
