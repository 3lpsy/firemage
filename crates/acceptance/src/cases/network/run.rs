//! Host-only IPv4 and Firemage-only egress (HTTP, HTTPS, TCP tunnel, SOCKS5 TCP and UDP).

use crate::{
    cases::{
        egress::{API_KEY, Dummy, EgressFixture, NETWORK_LINK_PREFIX},
        run::{PROBE, ensure},
    },
    servers::{Origin, Reply},
};
use firemage_test_host::{guest, session::Session, wait};
use serde_json::json;
use std::{
    collections::BTreeSet,
    net::{IpAddr, Ipv4Addr},
    time::Duration,
};

pub fn run(session: &mut Session<'_>) -> anyhow::Result<()> {
    // Initialize the egress manager immediately so the 120s SOCKS UDP startup hold overlaps
    // host_only and multi-VM isolation rather than stalling the case at the end.
    let _ = session.api()?.download("/v1/egress/ca")?;
    let pid = std::process::id();
    host_only(session, 20 + (pid % 40) as u8)?;
    super::isolation::run(session, 100 + (pid % 20) as u8, (pid % 1000) as u16)?;
    egress(session, 60 + (pid % 40) as u8)
}

fn host_only(session: &Session<'_>, suffix: u8) -> anyhow::Result<()> {
    let (allowed, denied) = (
        Ipv4Addr::new(198, 18, suffix, 1),
        Ipv4Addr::new(198, 18, suffix, 2),
    );
    let (gateway, guest) = (
        Ipv4Addr::new(198, 19, suffix, 1),
        Ipv4Addr::new(198, 19, suffix, 2),
    );
    let _dummy = Dummy::create(
        &format!("{NETWORK_LINK_PREFIX}t{:x}", std::process::id()),
        &[IpAddr::V4(allowed), IpAddr::V4(denied)],
    )?;
    let endpoint = |_: &crate::servers::Request| Reply {
        status: 200,
        body: b"host-endpoint-ok\n".to_vec(),
    };
    let reachable = Origin::start((allowed, 0).into(), None, endpoint)?;
    let blocked = Origin::start((denied, 0).into(), None, endpoint)?;
    let name = "host-only-acceptance";
    session.post(
        "/v1/networks",
        &json!({
            "name": name, "subnet": format!("198.19.{suffix}.0/24"), "gateway": gateway,
            "policy": {"mode": "host-only", "address": allowed},
        }),
    )?;
    session.track_network(name);
    let script = format!(
        "set -eu\nip link set lo up\nip link set eth0 up\n\
         ip addr add {guest}/24 dev eth0 2>/dev/null || true\n\
         ip route add default via {gateway} dev eth0 2>/dev/null || true\n\
         {PROBE} http GET http://{allowed}:{}/ --direct --body host-endpoint-ok\n\
         {PROBE} http GET http://{denied}:{}/ --direct --unreachable\n\
         printf 'host-only-ok\\n' > /firemage/output/result\n",
        reachable.port(),
        blocked.port()
    );
    let vm = session.define(&guest::merged(
        guest::definition("host-only-policy", &script, &session.host.rootfs),
        json!({"network": {"network": name, "address": guest, "mac": "02:fc:00:00:00:02"}}),
    ))?;
    session.action(&vm, "start")?;
    session.wait_state(&vm, "stopped", Duration::from_secs(120))?;
    expect_outputs(session, &vm, "host-only-ok")?;
    ensure(blocked.requests()?.is_empty(), || {
        "the denied host address was reached".into()
    })
}

fn egress(session: &Session<'_>, suffix: u8) -> anyhow::Result<()> {
    let fx = EgressFixture::start(session, "firemage-only-acceptance", suffix)?;
    let (target, gateway) = (fx.target, fx.gateway);
    let (plain, tls, host, api) = (
        fx.plain.port(),
        fx.tls.port(),
        fx.host_service.port(),
        session.port,
    );
    let (socks_tcp, socks_tcp_denied, socks_udp, socks_udp_denied) = (
        fx.socks_tcp_echo.port(),
        fx.socks_tcp_denied.port(),
        fx.socks_udp_echo.port(),
        fx.socks_udp_denied.port(),
    );
    let script = format!(
        "set -eu\n[ -n \"$http_proxy\" ]\n[ -f \"$CURL_CA_BUNDLE\" ]\n\
         [ -n \"$FIREMAGE_SOCKS5_PROXY\" ]\n\
         {PROBE} http GET http://{target}:{plain}/allowed --header 'Authorization: attacker-value' --body egress-origin-ok\n\
         {PROBE} http GET https://{target}:{tls}/allowed --body egress-origin-ok\n\
         {PROBE} http GET https://{target}:{tls}/denied --status 403\n\
         {PROBE} http POST https://{target}:{tls}/allowed --status 403\n\
         {PROBE} http GET http://{target}:{plain}/allowed --direct --unreachable\n\
         {PROBE} http GET http://{gateway}:{host}/ --direct --unreachable\n\
         {PROBE} http GET https://{gateway}:{api}/health --direct --insecure --unreachable\n\
         {PROBE} http GET http://{gateway}:19091/ --direct --unreachable\n\
         {PROBE} tunnel {gateway}:19090\n\
         {PROBE} socks5-tcp {gateway}:1080 {target}:{socks_tcp}\n\
         {PROBE} socks5-tcp {gateway}:1080 {target}:{socks_tcp_denied} --denied\n\
         {PROBE} socks5-udp {gateway}:1080 {target}:{socks_udp}\n\
         {PROBE} socks5-udp {gateway}:1080 {target}:{socks_udp_denied} --denied\n\
         printf 'egress-policy-ok\\n' > /firemage/output/result\n"
    );
    let vm = session.define(&guest::merged(
        guest::definition("firemage-only-egress", &script, &session.host.rootfs),
        json!({
            "network": {"network": fx.network, "address": fx.guest, "mac": "02:fc:00:00:00:04"},
            "egress": fx.policy,
        }),
    ))?;
    wait::condition(
        "SOCKS UDP startup quarantine",
        Duration::from_secs(160),
        || {
            Ok(
                session.get(&format!("/v1/vms/{vm}/egress"))?["socks"]["udp_startup_hold_secs"]
                    .as_u64()
                    == Some(0),
            )
        },
    )?;
    // `udp_startup_hold_secs` truncates sub-second remainders to 0.
    std::thread::sleep(Duration::from_secs(2));
    session.action(&vm, "start")?;
    session.wait_state(&vm, "stopped", Duration::from_secs(180))?;
    expect_outputs(session, &vm, "egress-policy-ok")?;
    let bearer = format!("Bearer {API_KEY}");
    for (name, origin) in [("plain", &fx.plain), ("TLS", &fx.tls)] {
        let requests = origin.requests()?;
        ensure(
            !requests.is_empty()
                && requests.iter().all(|request| {
                    request.method == "GET"
                        && request.header("Authorization") == Some(bearer.as_str())
                }),
            || {
                format!(
                    "{name} origin saw a refused method or no injected credential: {requests:?}"
                )
            },
        )?;
    }
    let expected = |ports: &[u16]| {
        ports
            .iter()
            .map(|port| format!("{target}:{port}"))
            .collect::<BTreeSet<_>>()
    };
    let upstream = fx.upstream.seen()?;
    let tls_upstream = fx.tls_upstream.seen()?;
    ensure(upstream == expected(&[plain, fx.echo.port()]), || {
        format!("plain upstream tunnelled {upstream:?}")
    })?;
    ensure(tls_upstream == expected(&[tls]), || {
        format!("TLS upstream tunnelled {tls_upstream:?}")
    })?;
    ensure(fx.host_service.requests()?.is_empty(), || {
        "the guest bypassed to a host service".into()
    })?;
    ensure(fx.socks_tcp_denied.requests()?.is_empty(), || {
        "denied SOCKS5 TCP destination was reached".into()
    })?;
    ensure(
        fx.socks_udp_echo.packets() >= 1 && fx.socks_udp_denied.packets() == 0,
        || {
            format!(
                "SOCKS5 UDP counts: echo {}, denied {}",
                fx.socks_udp_echo.packets(),
                fx.socks_udp_denied.packets()
            )
        },
    )
}

/// The guest exited zero and wrote `result`; otherwise its console explains why.
pub fn expect_outputs(session: &Session<'_>, vm: &str, result: &str) -> anyhow::Result<()> {
    let code = session.output(vm, "exit-code")?;
    let console = || session.console(vm).unwrap_or_default();
    ensure(code == b"0\n", || {
        format!("guest exit {code:?}: {}", console())
    })?;
    let written = session.output(vm, "result")?;
    ensure(written == format!("{result}\n").as_bytes(), || {
        format!("result {written:?}")
    })
}
