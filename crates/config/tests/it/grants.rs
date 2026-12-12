use firemage_config::{Config, GrantOwner, GrantProxy, Server};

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
