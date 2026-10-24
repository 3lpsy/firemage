use clap::Parser;
use firemage_config::{Config, GrantOwner, GrantProxy, Server};

#[derive(Parser)]
struct Options {
    #[command(flatten)]
    server: Server,
}

const ID: &str = "0000000a-0000-4000-8000-000000000001";

fn server(grant: &str, relay: &str) -> anyhow::Result<Server> {
    let config: Config = toml::from_str(&format!(
        "[[server.outbound_dns_delegations]]\n{grant}\nhosts = ['git.example.com']\n\
         [[server.socks_udp_relay_grants]]\n{relay}\nrelays = ['192.0.2.0/24']\n"
    ))?;
    config.server.validate()?;
    Ok(config.server)
}

#[test]
fn name_grants_validate_usernames_and_stored_aliases() {
    let names = "owner_username = 'admin'\nproxy_alias = 'pre 0.23 alias'";
    let parsed = server(names, names).unwrap();
    let dns = &parsed.outbound_dns_delegations.unwrap()[0];
    assert_eq!(dns.owner, GrantOwner::Username("admin".into()));
    assert_eq!(dns.proxy, GrantProxy::Alias("pre 0.23 alias".into()));
    let relay = &parsed.socks_udp_relay_grants.unwrap()[0];
    assert_eq!(relay.owner, GrantOwner::Username("admin".into()));
    server(
        &format!("owner = '{ID}'\nproxy_alias = 'gateway'"),
        &format!("owner_username = 'ci_user-1'\nproxy = '{ID}'"),
    )
    .unwrap();
    for invalid in [
        "owner_username = 'bad name'\nproxy_alias = 'gateway'",
        "owner_username = ''\nproxy_alias = 'gateway'",
        &format!(
            "owner_username = '{}'\nproxy_alias = 'gateway'",
            "a".repeat(65)
        ),
        "owner_username = 'admin'\nproxy_alias = ' padded'",
        "owner_username = 'admin'\nproxy_alias = 'tab\tinside'",
        &format!(
            "owner_username = 'admin'\nproxy_alias = '{}'",
            "a".repeat(129)
        ),
    ] {
        let valid = "owner_username = 'admin'\nproxy_alias = 'gateway'";
        assert!(server(invalid, valid).is_err(), "DNS {invalid}");
        assert!(server(valid, invalid).is_err(), "SOCKS {invalid}");
    }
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
