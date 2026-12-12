//! The egress fixture: origins on a dummy interface the guest can only reach through Firemage's
//! proxy, two authenticating upstreams, SOCKS5 TCP/UDP targets, a host service and an echo.

use crate::servers::{ConnectProxy, Listener, Origin, Reply, UdpEcho, freebind, server_config};
use firemage_test_host::{process, session::Session, tls};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    net::{IpAddr, Ipv4Addr, SocketAddrV4},
    process::Command,
    time::Duration,
};

pub const API_KEY: &str = "guest-proxy-test-secret";
/// Dummy link prefix owned exclusively by the `network` case so parallel scans never collide.
pub const NETWORK_LINK_PREFIX: &str = "fmaccn";
const PROXY_USER: &str = "proxy-user";
const PROXY_PASSWORD: &str = "proxy-test-password";

/// A dummy link holding test IPv4/IPv6 addresses; deleted when dropped.
pub struct Dummy(String);

impl Dummy {
    pub fn create(name: &str, addresses: &[IpAddr]) -> anyhow::Result<Self> {
        let run = |arguments: &[&str]| {
            let mut command = Command::new("ip");
            command.args(arguments);
            process::checked(&mut command, Duration::from_secs(10)).map(|_| ())
        };
        run(&["link", "add", name, "type", "dummy"])?;
        let dummy = Self(name.to_owned());
        for address in addresses {
            match address {
                IpAddr::V4(v4) => run(&["addr", "add", &format!("{v4}/32"), "dev", name])?,
                IpAddr::V6(v6) => {
                    run(&[
                        "-6",
                        "addr",
                        "add",
                        &format!("{v6}/128"),
                        "dev",
                        name,
                        "nodad",
                    ])?;
                }
            }
        }
        run(&["link", "set", name, "up"])?;
        Ok(dummy)
    }
}

impl Drop for Dummy {
    fn drop(&mut self) {
        let mut command = Command::new("ip");
        command.args(["link", "delete", &self.0]);
        if let Err(error) = process::checked(&mut command, Duration::from_secs(10)) {
            eprintln!("dummy link {}: {error:#}", self.0);
        }
    }
}

/// Answers 200 only when Firemage injected the API key, whatever the guest sent.
pub fn credentialed_origin(request: &crate::servers::Request) -> Reply {
    let authorized = request.header("Authorization") == Some(&format!("Bearer {API_KEY}"));
    Reply {
        status: if authorized { 200 } else { 401 },
        body: if authorized {
            b"egress-origin-ok\n".to_vec()
        } else {
            b"missing-credential\n".to_vec()
        },
    }
}

pub struct EgressFixture {
    pub target: Ipv4Addr,
    pub gateway: Ipv4Addr,
    pub guest: Ipv4Addr,
    pub network: String,
    pub plain: Origin,
    pub tls: Origin,
    pub echo: Listener,
    pub socks_tcp_echo: Listener,
    pub socks_tcp_denied: Origin,
    pub socks_udp_echo: UdpEcho,
    pub socks_udp_denied: UdpEcho,
    pub host_service: Origin,
    pub upstream: ConnectProxy,
    pub tls_upstream: ConnectProxy,
    /// Inline egress definition: HTTP/HTTPS rules, a TCP tunnel, and SOCKS5 TCP/UDP allow rules.
    pub policy: Value,
    _dummy: Dummy,
}

impl EgressFixture {
    /// Uses 198.18.`suffix`.0 for origins and 198.19.`suffix`.0/24 for the Firemage-only network.
    pub fn start(session: &Session<'_>, network: &str, suffix: u8) -> anyhow::Result<Self> {
        let target = Ipv4Addr::new(198, 18, suffix, 1);
        let dummy = Dummy::create(
            &format!("{NETWORK_LINK_PREFIX}e{:x}", std::process::id()),
            &[IpAddr::V4(target)],
        )?;
        let certificate = tls::self_signed(&[&target.to_string()])?;
        let bind = (target, 0).into();
        let plain = Origin::start(bind, None, credentialed_origin)?;
        let tls = Origin::start(
            bind,
            Some(server_config(&certificate, None)?),
            credentialed_origin,
        )?;
        let echo = Listener::echo(bind)?;
        let socks_tcp_echo = Listener::echo(bind)?;
        let socks_tcp_denied = Origin::start(bind, None, |_| Reply {
            status: 200,
            body: b"unexpected\n".to_vec(),
        })?;
        let socks_udp_echo = UdpEcho::start(bind)?;
        let socks_udp_denied = UdpEcho::start(bind)?;
        let gateway = Ipv4Addr::new(198, 19, suffix, 1);
        // A host service on the gateway the guest must not reach; never on every interface.
        let host_service = Origin::start_on(
            freebind(SocketAddrV4::new(gateway, 0))?,
            None,
            credentialed_origin,
        )?;
        let targets: BTreeSet<String> = [plain.port(), tls.port(), echo.port()]
            .iter()
            .map(|port| format!("{target}:{port}"))
            .collect();
        let loopback = (Ipv4Addr::LOCALHOST, 0).into();
        let upstream = ConnectProxy::start(loopback, PROXY_USER, PROXY_PASSWORD, targets.clone())?;
        let tls_upstream = ConnectProxy::start(loopback, PROXY_USER, PROXY_PASSWORD, targets)?;
        for (name, value) in [
            ("egress-api-key", API_KEY),
            ("egress-proxy-password", PROXY_PASSWORD),
        ] {
            session.put(&format!("/v1/secrets/{name}"), &json!({"value": value}))?;
        }
        session.post(
            "/v1/networks",
            &json!({
                "name": network, "subnet": format!("198.19.{suffix}.0/24"), "gateway": gateway,
                "policy": {"mode": "firemage-only"},
            }),
        )?;
        session.track_network(network);
        let proxy = |alias: &str, port: u16| -> anyhow::Result<String> {
            let created = session.post(
                "/v1/egress/proxies",
                &json!({"alias": alias, "proxy": {
                    "url": format!("http://127.0.0.1:{port}"), "dns": "server",
                    "username": PROXY_USER, "password": {"secret": "egress-proxy-password"},
                }}),
            )?;
            let id = created["id"].as_str().map(str::to_owned);
            id.ok_or_else(|| anyhow::anyhow!("upstream proxy {alias} has no id: {created}"))
        };
        let via = |id: String| json!({"route": {"mode": "proxy", "proxy": id}, "dns": "server"});
        let (plain_via, tls_via) = (
            via(proxy("plain-upstream", upstream.port())?),
            via(proxy("tls-upstream", tls_upstream.port())?),
        );
        let rule = |scheme: &str, port: u16, connection: &Value| {
            json!({
                "connection": connection, "scheme": scheme, "host": target, "port": port,
                "methods": ["GET"], "path_prefix": "/allowed", "allowed_ips": [format!("{target}/32")],
                "headers": {"Authorization": {"secret": "egress-api-key", "prefix": "Bearer "}},
            })
        };
        let socks_rule = |transport: &str, port: u16| {
            json!({
                "transport": transport,
                "destination": {"kind": "network", "cidr": format!("{target}/32")},
                "ports": {"first": port, "last": port},
                "connection": {"route": {"mode": "direct"}},
            })
        };
        let policy = json!({
            "http": {"port": 3128, "upstream_ca_pem": certificate.certificate_pem,
                     "rules": [rule("http", plain.port(), &plain_via), rule("https", tls.port(), &tls_via)]},
            "tunnels": [{"connection": plain_via, "name": "echo", "listen_port": 19090,
                         "target_host": target, "target_port": echo.port(), "allowed_ips": [format!("{target}/32")]}],
            "socks": [
                socks_rule("tcp", socks_tcp_echo.port()),
                socks_rule("udp", socks_udp_echo.port()),
            ],
        });
        Ok(Self {
            target,
            gateway,
            guest: Ipv4Addr::new(198, 19, suffix, 2),
            network: network.to_owned(),
            plain,
            tls,
            echo,
            socks_tcp_echo,
            socks_tcp_denied,
            socks_udp_echo,
            socks_udp_denied,
            host_service,
            upstream,
            tls_upstream,
            policy,
            _dummy: dummy,
        })
    }
}
