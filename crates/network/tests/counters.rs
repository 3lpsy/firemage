use firemage_network::{Counter, parse_counters};

// Shape of `nft -j list table netdev fm...` on nftables 1.0.x: rules carry expr arrays.
const LISTING: &str = r#"{"nftables": [{"metainfo": {"version": "1.0.9", "release_name": "Old Doc Yak #3", "json_schema_version": 1}},
{"table": {"family": "netdev", "name": "fm0123456789", "handle": 7}},
{"chain": {"family": "netdev", "table": "fm0123456789", "name": "ingress", "handle": 1, "type": "filter", "hook": "ingress", "prio": -500, "dev": "fm0123456789", "policy": "drop"}},
{"rule": {"family": "netdev", "table": "fm0123456789", "chain": "ingress", "handle": 2, "comment": "spoof-log", "expr": [{"match": {"op": "!=", "left": {"payload": {"protocol": "ether", "field": "saddr"}}, "right": "02:00:00:00:00:02"}}, {"limit": {"rate": 2000, "burst": 200, "per": "second"}}, {"log": {"group": 4097, "snaplen": 128}}]}},
{"rule": {"family": "netdev", "table": "fm0123456789", "chain": "ingress", "handle": 3, "comment": "spoof", "expr": [{"match": {"op": "!=", "left": {"payload": {"protocol": "ether", "field": "saddr"}}, "right": "02:00:00:00:00:02"}}, {"counter": {"packets": 4, "bytes": 256}}, {"drop": null}]}},
{"rule": {"family": "netdev", "table": "fm0123456789", "chain": "ingress", "handle": 4, "comment": "proxy", "expr": [{"counter": {"packets": 120, "bytes": 65000}}, {"accept": null}]}},
{"rule": {"family": "netdev", "table": "fm0123456789", "chain": "ingress", "handle": 5, "comment": "denied", "expr": [{"counter": {"packets": 9, "bytes": 900}}]}},
{"rule": {"family": "netdev", "table": "fm0123456789", "chain": "egress", "handle": 6, "comment": "denied", "expr": [{"counter": {"packets": 1, "bytes": 60}}]}},
{"rule": {"family": "netdev", "table": "fm0123456789", "chain": "egress", "handle": 7, "expr": [{"counter": {"packets": 5, "bytes": 5}}, {"accept": null}]}}
]}"#;

#[test]
fn counters_are_keyed_by_comment_and_summed_across_chains() {
    let counters = parse_counters(LISTING.as_bytes()).unwrap();
    assert_eq!(
        counters["spoof"],
        Counter {
            packets: 4,
            bytes: 256
        }
    );
    assert_eq!(counters["proxy"].packets, 120);
    assert_eq!(
        counters["denied"],
        Counter {
            packets: 10,
            bytes: 960
        }
    );
    assert!(
        !counters.contains_key("spoof-log"),
        "log rules have no counter"
    );
    assert_eq!(counters.len(), 3, "uncommented rules are ignored");
    assert!(parse_counters(b"not json").is_err());
    assert!(parse_counters(b"{}").unwrap().is_empty());
}
