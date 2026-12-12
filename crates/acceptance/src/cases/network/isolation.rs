//! Dual-stack IPv4+IPv6 concurrent multi-VM isolation: two VMs on one daemon run under distinct
//! jailed UIDs, cannot reach each other on IPv4 or IPv6, and enforce IPv6 host-only allow/drop.

use crate::{
    cases::{
        egress::{Dummy, NETWORK_LINK_PREFIX},
        jail,
        run::{PROBE, ensure},
    },
    servers::{Origin, Reply},
};
use firemage_test_host::{guest, session::Session};
use serde_json::json;
use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    path::PathBuf,
    time::Duration,
};

const LONG: Duration = Duration::from_secs(120);

pub fn run(session: &Session<'_>, suffix: u8, v6_id: u16) -> anyhow::Result<()> {
    let (allowed_v4, denied_v4) = (
        Ipv4Addr::new(198, 18, suffix, 1),
        Ipv4Addr::new(198, 18, suffix, 2),
    );
    let (allowed_v6, denied_v6) = (
        Ipv6Addr::new(0xfd70, 0xac01, v6_id, 0, 0, 0, 0, 1),
        Ipv6Addr::new(0xfd70, 0xac01, v6_id, 0, 0, 0, 0, 2),
    );
    let (gateway_v4, guest_a_v4, guest_b_v4) = (
        Ipv4Addr::new(198, 19, suffix, 1),
        Ipv4Addr::new(198, 19, suffix, 2),
        Ipv4Addr::new(198, 19, suffix, 3),
    );
    let (gateway_v6, guest_a_v6, guest_b_v6) = (
        Ipv6Addr::new(0xfd70, 0xac00, v6_id, 0, 0, 0, 0, 1),
        Ipv6Addr::new(0xfd70, 0xac00, v6_id, 0, 0, 0, 0, 2),
        Ipv6Addr::new(0xfd70, 0xac00, v6_id, 0, 0, 0, 0, 3),
    );
    let _dummy = Dummy::create(
        &format!("{NETWORK_LINK_PREFIX}i{:x}", std::process::id()),
        &[
            IpAddr::V4(allowed_v4),
            IpAddr::V4(denied_v4),
            IpAddr::V6(allowed_v6),
            IpAddr::V6(denied_v6),
        ],
    )?;
    let reply = |_: &crate::servers::Request| Reply {
        status: 200,
        body: b"dual-stack-ok\n".to_vec(),
    };
    let ok_v4 = Origin::start(SocketAddr::new(IpAddr::V4(allowed_v4), 0), None, reply)?;
    let no_v4 = Origin::start(SocketAddr::new(IpAddr::V4(denied_v4), 0), None, reply)?;
    let ok_v6 = Origin::start(SocketAddr::new(IpAddr::V6(allowed_v6), 0), None, reply)?;
    let no_v6 = Origin::start(SocketAddr::new(IpAddr::V6(denied_v6), 0), None, reply)?;
    let network = "isolation-dual-stack";
    session.post(
        "/v1/networks",
        &json!({
            "name": network,
            "subnet": format!("198.19.{suffix}.0/24"),
            "gateway": gateway_v4,
            "subnet6": format!("fd70:ac00:{v6_id:x}::/64"),
            "gateway6": gateway_v6,
            "policy": {"mode": "host-only", "address": allowed_v4, "address6": allowed_v6},
        }),
    )?;
    session.track_network(network);
    let peer_script = format!(
        "set -eu\n\
         {PROBE} listen-tcp {guest_b_v4}:9100 &\n\
         {PROBE} listen-tcp [{guest_b_v6}]:9100 &\n\
         sleep 1\n\
         echo ISOLATION_PEER_READY\n\
         sleep 300\n"
    );
    let probe_script = format!(
        "set -eu\n\
         {PROBE} http GET http://{allowed_v4}:{}/ --direct --body dual-stack-ok\n\
         {PROBE} http GET http://[{allowed_v6}]:{}/ --direct --body dual-stack-ok\n\
         {PROBE} http GET http://{denied_v4}:{}/ --direct --unreachable\n\
         {PROBE} http GET http://[{denied_v6}]:{}/ --direct --unreachable\n\
         {PROBE} http GET http://{guest_b_v4}:9100/ --direct --unreachable\n\
         {PROBE} http GET http://[{guest_b_v6}]:9100/ --direct --unreachable\n\
         echo ISOLATION_CHECKS_DONE\n\
         sleep 300\n",
        ok_v4.port(),
        ok_v6.port(),
        no_v4.port(),
        no_v6.port()
    );
    let vm_b = session.define(&guest::merged(
        guest::definition("isolation-peer", &peer_script, &session.host.rootfs),
        json!({
            "kind": "persistent",
            "network": {
                "network": network,
                "address": guest_b_v4,
                "address6": guest_b_v6,
                "mac": "02:fc:00:00:00:13",
            },
        }),
    ))?;
    let vm_a = session.define(&guest::merged(
        guest::definition("isolation-probe", &probe_script, &session.host.rootfs),
        json!({
            "kind": "persistent",
            "network": {
                "network": network,
                "address": guest_a_v4,
                "address6": guest_a_v6,
                "mac": "02:fc:00:00:00:12",
            },
        }),
    ))?;
    session.action(&vm_b, "start")?;
    session.wait_console(&vm_b, "ISOLATION_PEER_READY", LONG)?;
    session.action(&vm_a, "start")?;
    session.wait_console(&vm_a, "ISOLATION_CHECKS_DONE", LONG)?;
    let (sock_a, sock_b) = (vm_socket(session, &vm_a)?, vm_socket(session, &vm_b)?);
    jail::ensure_jailed(session, &vm_a, &sock_a, 128)?;
    jail::ensure_jailed(session, &vm_b, &sock_b, 128)?;
    let (uid_a, uid_b) = (jail::peer_uid(&sock_a)?, jail::peer_uid(&sock_b)?);
    let range = session.slot.ids.base..session.slot.ids.base + session.slot.ids.count;
    ensure(
        uid_a != uid_b && range.contains(&uid_a) && range.contains(&uid_b),
        || format!("concurrent VMs did not get distinct reserved UIDs: {uid_a} vs {uid_b}"),
    )?;
    for vm in [&vm_a, &vm_b] {
        session.action(vm, "stop")?;
        session.wait_state(vm, "stopped", LONG)?;
    }
    ensure(
        !ok_v4.requests()?.is_empty() && !ok_v6.requests()?.is_empty(),
        || "dual-stack allowed endpoints did not receive traffic".into(),
    )?;
    ensure(
        no_v4.requests()?.is_empty() && no_v6.requests()?.is_empty(),
        || "dual-stack denied endpoints were reached".into(),
    )
}

fn vm_socket(session: &Session<'_>, vm: &str) -> anyhow::Result<PathBuf> {
    let jail = session.data.join("jailer/firecracker").join(vm);
    for entry in std::fs::read_dir(session.data.join("sockets"))?.flatten() {
        let path = entry.path();
        if std::fs::read_link(&path).is_ok_and(|target| target.starts_with(&jail)) {
            return Ok(path);
        }
    }
    anyhow::bail!("no jailer socket found for VM {vm}")
}
