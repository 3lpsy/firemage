use clap::Parser;
use firemage_config::GrantOwner;

#[derive(Parser)]
struct Options {
    #[command(flatten)]
    server: firemage_cli_config::ServerArgs,
}

#[test]
fn flag_parse_errors_name_both_subject_forms() {
    for (flag, value, keys) in [
        (
            "--outbound-dns-delegations",
            "owner = 'x'\nowner_username = 'y'\nproxy = 'z'\nhosts = ['a.example']",
            "owner or owner_username, proxy or proxy_alias, and hosts",
        ),
        (
            "--socks-udp-relay-grants",
            "owner_username = 'y'\nrelays = ['192.0.2.0/24']",
            "owner or owner_username, proxy or proxy_alias, and relays",
        ),
    ] {
        let error = match Options::try_parse_from(["firemage", flag, value]) {
            Ok(_) => panic!("{flag} accepted {value}"),
            Err(error) => error.to_string(),
        };
        assert!(error.contains(keys), "{error}");
    }
    let options = Options::try_parse_from([
        "firemage",
        "--outbound-dns-delegations",
        "owner_username = 'admin'\nproxy_alias = 'gateway'\nhosts = ['git.example.com']",
    ])
    .unwrap();
    assert_eq!(
        options.server.outbound_dns_delegations.unwrap()[0].owner,
        GrantOwner::Username("admin".into())
    );
}
