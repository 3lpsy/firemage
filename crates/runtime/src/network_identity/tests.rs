use super::*;
use serde_json::json;

fn network(value: serde_json::Value) -> NetworkSpec {
    serde_json::from_value(value).unwrap()
}
fn attachment(value: serde_json::Value) -> NetworkAttachment {
    serde_json::from_value(value).unwrap()
}

#[test]
fn fill_assigns_each_enabled_family_and_keeps_explicit_values() {
    let dual = network(
        json!({"name":"dual","subnet":"10.9.0.0/29","gateway":"10.9.0.1",
        "subnet6":"fd09::/126","gateway6":"fd09::1"}),
    );
    let reserved = BTreeSet::from(["10.9.0.2".parse().unwrap()]);
    let mut all = NetworkAttachment::unassigned("dual".into());
    fill(&dual, &mut all, &reserved, &BTreeSet::new()).unwrap();
    assert_eq!(all.address.unwrap().to_string(), "10.9.0.3");
    assert_eq!(all.address6.unwrap().to_string(), "fd09::2");
    let mac = all.mac.clone().unwrap();
    assert!(mac.starts_with("02:") && firemage_wire::ensure_mac(&mac).is_ok());
    dual.identity(&all).unwrap();
    let mut partial = attachment(json!({"network":"dual","address":"10.9.0.5"}));
    fill(&dual, &mut partial, &reserved, &BTreeSet::new()).unwrap();
    assert_eq!(partial.address.unwrap().to_string(), "10.9.0.5");
    assert!(partial.address6.is_some() && partial.mac.is_some());

    let v6 = network(json!({"name":"v6","subnet6":"fd09::/126","gateway6":"fd09::1"}));
    let mut only = NetworkAttachment::unassigned("v6".into());
    fill(&v6, &mut only, &BTreeSet::new(), &BTreeSet::new()).unwrap();
    assert!(only.address.is_none() && only.address6.is_some());
    let full = BTreeSet::from(["fd09::2", "fd09::3"].map(|ip| ip.parse().unwrap()));
    let mut exhausted = NetworkAttachment::unassigned("v6".into());
    let error = fill(&v6, &mut exhausted, &full, &BTreeSet::new()).unwrap_err();
    assert_eq!(
        error.to_string(),
        "network has no unused IPv6 guest addresses"
    );
}

#[test]
fn inherit_keeps_the_stored_identity_and_only_the_mac_across_networks() {
    let old = attachment(json!({"network":"a","address":"10.9.0.4","mac":"02:00:00:00:00:09"}));
    let mut same = NetworkAttachment::unassigned("a".into());
    inherit(&mut same, &old);
    assert_eq!(
        serde_json::to_value(&same).unwrap(),
        serde_json::to_value(&old).unwrap()
    );
    let mut explicit = attachment(json!({"network":"a","address":"10.9.0.5"}));
    inherit(&mut explicit, &old);
    assert_eq!(explicit.address.unwrap().to_string(), "10.9.0.5");
    let mut moved = NetworkAttachment::unassigned("b".into());
    inherit(&mut moved, &old);
    assert!(moved.address.is_none() && moved.mac == old.mac);
}

#[tokio::test]
async fn concurrent_defines_duplicates_and_edits_keep_identities_unique() {
    let directory = tempfile::tempdir().unwrap();
    let db = firemage_queries::connect("sqlite::memory:").await.unwrap();
    let owner = firemage_queries::add_user(&db, "owner".into(), None, true, None)
        .await
        .unwrap()
        .id;
    let runtime = Runtime::new(
        db,
        firemage_config::Server {
            data_dir: Some(directory.path().into()),
            ..Default::default()
        },
    );
    for (name, subnet, gateway) in [
        ("auto", "10.231.7.0/24", "10.231.7.1"),
        ("other", "10.231.8.0/24", "10.231.8.1"),
    ] {
        runtime
            .create_network(
                &owner,
                network(json!({"name":name,"subnet":subnet,"gateway":gateway})),
            )
            .await
            .unwrap();
    }
    let spec = |name: &str| -> VmSpec {
        serde_json::from_value(json!({"name":name,"network":{"network":"auto"}})).unwrap()
    };
    let (a, b) = tokio::join!(
        runtime.define(&owner, spec("a")),
        runtime.define(&owner, spec("b"))
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    let (c, d) = tokio::join!(
        runtime.duplicate_vm(&owner, &a.id, "c"),
        runtime.duplicate_vm(&owner, &a.id, "d")
    );
    let vms = [a, b, c.unwrap(), d.unwrap()];
    let identities: Vec<_> = vms
        .iter()
        .map(|vm| vm.spec.network.clone().unwrap())
        .collect();
    let addresses: BTreeSet<_> = identities.iter().map(|net| net.address).collect();
    let macs: BTreeSet<_> = identities.iter().map(|net| net.mac.clone()).collect();
    assert_eq!((addresses.len(), macs.len()), (4, 4));

    let mut taken = spec("e");
    taken.network.as_mut().unwrap().address = identities[0].address;
    let error = runtime.define(&owner, taken).await.unwrap_err().to_string();
    assert!(error.contains("already assigned"), "{error}");

    let mut moved = vms[0].spec.clone();
    moved.network = Some(NetworkAttachment::unassigned("other".into()));
    let moved = runtime.update(&owner, &vms[0].id, moved).await.unwrap();
    let moved = moved.spec.network.unwrap();
    assert_eq!(moved.address.unwrap().to_string(), "10.231.8.2");
    assert_eq!(moved.mac, identities[0].mac);
}
