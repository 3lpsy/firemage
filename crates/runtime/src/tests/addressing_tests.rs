use super::*;

#[test]
fn suggestion_skips_gateway_reservations_and_wraps_inside_small_subnets() {
    let net: NetworkSpec = serde_json::from_value(
        serde_json::json!({"name":"review","subnet":"10.77.1.0/29","gateway":"10.77.1.1"}),
    )
    .unwrap();
    let mut reserved = BTreeSet::from([
        "10.77.1.2".parse::<IpAddr>().unwrap(),
        "10.77.1.3".parse::<IpAddr>().unwrap(),
    ]);
    assert_eq!(
        suggest_address(&net, &reserved).unwrap().to_string(),
        "10.77.1.4"
    );
    reserved.extend([
        "10.77.1.4".parse::<IpAddr>().unwrap(),
        "10.77.1.5".parse::<IpAddr>().unwrap(),
        "10.77.1.6".parse::<IpAddr>().unwrap(),
    ]);
    assert!(suggest_address(&net, &reserved).is_none());
    let net: NetworkSpec = serde_json::from_value(
        serde_json::json!({"name":"review","subnet":"10.77.1.0/30","gateway":"10.77.1.2"}),
    )
    .unwrap();
    assert_eq!(
        suggest_address(&net, &BTreeSet::new()).unwrap().to_string(),
        "10.77.1.1"
    );
}

#[test]
fn ipv6_suggestion_finds_a_gap_without_enumerating_the_pool() {
    let net: NetworkSpec = serde_json::from_value(serde_json::json!({
        "name":"v6","subnet6":"fd12::/64","gateway6":"fd12::1"
    }))
    .unwrap();
    let reserved = ["fd12::2", "fd12::3", "fd12::ffff:ffff:ffff:ffff"]
        .map(|ip| ip.parse().unwrap())
        .into();
    assert_eq!(
        suggest_address6(&net, &reserved).unwrap().to_string(),
        "fd12::4"
    );
    let small: NetworkSpec = serde_json::from_value(serde_json::json!({
        "name":"v6","subnet6":"fd12::/126","gateway6":"fd12::3"
    }))
    .unwrap();
    assert_eq!(
        suggest_address6(&small, &BTreeSet::new())
            .unwrap()
            .to_string(),
        "fd12::1"
    );
    let full = ["fd12::1", "fd12::2"].map(|ip| ip.parse().unwrap()).into();
    assert!(suggest_address6(&small, &full).is_none());
    assert_eq!(
        gap(u128::MAX - 1, u128::MAX, u128::MAX, [u128::MAX].into_iter()),
        Some(u128::MAX - 1)
    );
}

#[tokio::test]
async fn ipv6_reservations_are_global_and_owner_checks_precede_edit_exclusions() {
    use serde_json::json;
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap();
    let other = firemage_queries::add_user(&db, "other".into(), None, true, None)
        .await
        .unwrap();
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    for (user, name) in [(&owner.id, "one"), (&other.id, "two")] {
        runtime
            .create_network(
                user,
                serde_json::from_value(json!({
                    "name":name,"subnet6":"fd77:11::/126","gateway6":"fd77:11::1"
                }))
                .unwrap(),
            )
            .await
            .unwrap();
    }
    let attachment = runtime
        .suggest_network_address(&owner.id, "one", None)
        .await
        .unwrap();
    assert_eq!(attachment.address, None);
    let vm = runtime
        .define(
            &owner.id,
            serde_json::from_value(json!({
                "name":"first", "network":attachment
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    let next = runtime
        .suggest_network_address(&other.id, "two", None)
        .await
        .unwrap();
    assert_eq!(next.address6.unwrap().to_string(), "fd77:11::3");
    let mut collision = next.clone();
    collision.address6 = attachment.address6;
    assert!(
        runtime
            .ensure_network_address_available(&other.id, &collision, None)
            .await
            .is_err()
    );
    assert!(
        runtime
            .suggest_network_address(&other.id, "two", Some(&vm.id))
            .await
            .is_err()
    );
    assert!(
        runtime
            .ensure_network_address_available(&other.id, &collision, Some(&vm.id))
            .await
            .is_err()
    );
    runtime
        .ensure_network_address_available(&owner.id, &attachment, Some(&vm.id))
        .await
        .unwrap();
    let error = runtime
        .create_network(
            &owner.id,
            serde_json::from_value(json!({
                "name":"collision", "subnet6":"fd77:11::/126", "gateway6":attachment.address6
            }))
            .unwrap(),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("assigned to VM"), "{error}");
}
