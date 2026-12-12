use firemage_egress_policy::{
    Decision, EgressPolicy, HttpScheme, PolicyRevision, compose_policies,
};
use serde_json::{Value, json};

fn part(id: &str, value: Value) -> (PolicyRevision, EgressPolicy) {
    (
        PolicyRevision {
            id: id.into(),
            revision: 3,
        },
        serde_json::from_value(value).unwrap(),
    )
}

#[test]
fn ordered_rules_keep_credentials_and_ca_local_but_share_denies() {
    let first = part(
        "first",
        json!({"http":{"upstream_ca_pem":"-----BEGIN CERTIFICATE-----first-ca-----END CERTIFICATE-----", "rules":[
            {"host":"virtual.example", "rewrite_host":"api.example", "headers":{"Authorization":"first"}},
            {"host":"api.example", "headers":{"Authorization":"first"}}
        ]}}),
    );
    let second = part(
        "second",
        json!({"http":{"upstream_ca_pem":"-----BEGIN CERTIFICATE-----second-ca-----END CERTIFICATE-----", "rules":[
            {"host":"api.example", "headers":{"Authorization":"second"}},
            {"host":"api.example", "action":"deny", "path_prefix":"/admin"}
        ]}}),
    );
    let policy = compose_policies(vec![first.clone(), second.clone()], 8128).unwrap();
    let http = policy.http.unwrap();
    assert_eq!(http.port, 8128);
    assert_eq!(
        http.decide(HttpScheme::Https, "api.example", 443, "GET", "/", None),
        Decision::Allow(1)
    );
    assert_eq!(
        http.decide(
            HttpScheme::Https,
            "virtual.example",
            443,
            "GET",
            "/admin",
            None
        ),
        Decision::Deny(Some(3))
    );
    assert_eq!(
        http.rules[1].headers["Authorization"],
        firemage_egress_policy::ValueSource::Literal("first".into())
    );
    assert_eq!(
        http.rules[1].resolved.as_ref().unwrap().ca_pem.as_deref(),
        Some("-----BEGIN CERTIFICATE-----first-ca-----END CERTIFICATE-----")
    );
    assert_eq!(
        http.rules[2].resolved.as_ref().unwrap().ca_pem.as_deref(),
        Some("-----BEGIN CERTIFICATE-----second-ca-----END CERTIFICATE-----")
    );
    assert_eq!(
        http.rules[2].resolved.as_ref().unwrap().origin.policy.id,
        "second"
    );
    assert_eq!(http.rules[2].resolved.as_ref().unwrap().origin.index, 0);
    let reversed = compose_policies(vec![second, first], 8128).unwrap();
    assert_eq!(
        reversed.http.unwrap().rules[0].headers["Authorization"],
        firemage_egress_policy::ValueSource::Literal("second".into())
    );
}

#[test]
fn composition_rejects_conflicting_tunnels_ports_duplicates_and_aggregate_limits() {
    let tunnel = |name: &str, port: u16| json!({"tunnels":[{"name":name,"listen_port":port,"target_host":"api.example","target_port":443}]});
    for other in [tunnel("same", 9001), tunnel("different", 9000)] {
        let error = compose_policies(
            vec![part("first", tunnel("same", 9000)), part("second", other)],
            3128,
        )
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("first") && error.contains("second"),
            "{error}"
        );
    }
    assert!(
        compose_policies(
            vec![
                part("first", tunnel("one", 3128)),
                part("second", json!({"http":{"rules":[]}}))
            ],
            3128
        )
        .is_err()
    );
    assert!(
        compose_policies(vec![part("same", json!({})), part("same", json!({}))], 3128).is_err()
    );
    let rules = vec![json!({"host":"api.example"}); 129];
    assert!(
        compose_policies(
            vec![
                part("first", json!({"http":{"rules":rules}})),
                part("second", json!({"http":{"rules":rules}}))
            ],
            3128
        )
        .is_err()
    );
}

#[test]
fn untrusted_documents_cannot_supply_rule_provenance_or_inherit_other_ca() {
    let first = part(
        "first",
        json!({"http":{"upstream_ca_pem":"-----BEGIN CERTIFICATE-----first-ca-----END CERTIFICATE-----","rules":[{"host":"a.example"}]}}),
    );
    assert!(
        serde_json::from_value::<EgressPolicy>(json!({"sources":[{"id":"forged","revision":99}]}))
            .is_err()
    );
    assert!(
        serde_json::from_value::<EgressPolicy>(
            json!({"http":{"rules":[{"host":"b.example","resolved":{"ca_pem":"forged"}}]}})
        )
        .is_err()
    );
    let second = part("second", json!({"http":{"rules":[{"host":"b.example"}]}}));
    let result = compose_policies(vec![first, second], 3128).unwrap();
    assert_eq!(result.sources.len(), 2);
    let serialized = serde_json::to_value(&result).unwrap();
    assert!(serde_json::from_value::<EgressPolicy>(serialized).is_ok());
    let http = result.http.unwrap();
    assert!(http.upstream_ca_pem.is_none());
    let resolved = http.rules[1].resolved.as_ref().unwrap();
    assert_eq!(resolved.origin.policy.id, "second");
    assert!(resolved.ca_pem.is_none());
}
