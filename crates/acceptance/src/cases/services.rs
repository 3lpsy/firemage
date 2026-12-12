//! Case `services`: inbound TCP and UDP service maps publish guest listeners on granted host
//! ports, install real nftables TPROXY and return-guard rules, refuse denied/unpublished ports,
//! and leave no nftables tables or host routes after teardown.

use super::run::{PROBE, ensure};
use firemage_test_host::{guest, process, session::Session, wait};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket},
    process::Command,
    time::Duration,
};

const LONG: Duration = Duration::from_secs(120);

pub fn run(session: &mut Session<'_>) -> anyhow::Result<()> {
    let suffix = 140 + (std::process::id() % 20) as u8;
    let (gateway, guest_ip) = (
        Ipv4Addr::new(198, 19, suffix, 1),
        Ipv4Addr::new(198, 19, suffix, 2),
    );
    let network = "services-acceptance";
    session.post(
        "/v1/networks",
        &json!({
            "name": network,
            "subnet": format!("198.19.{suffix}.0/24"),
            "gateway": gateway,
            "policy": {"mode": "isolated"},
        }),
    )?;
    session.track_network(network);
    // Port 19999 is outside the session's granted 20000..=59999 range and must be refused.
    let denied_map = session.post(
        "/v1/service-maps",
        &json!({
            "definition": {
                "alias": "denied-port",
                "enabled": true,
                "listener": {"mode": "tcp", "bind": {"address": "127.0.0.1", "port": 19999}},
                "routes": [{"name": "blocked", "guest_port": 9001, "guest_family": "ipv4"}],
            },
        }),
    );
    ensure(denied_map.is_err(), || {
        "host policy allowed a service map on an ungranted port".into()
    })?;
    let script = format!(
        "set -eu\n\
         {PROBE} listen-tcp 0.0.0.0:9001 &\n\
         {PROBE} listen-tcp 0.0.0.0:9002 &\n\
         {PROBE} listen-udp 0.0.0.0:9003 &\n\
         sleep 1\n\
         echo SERVICES_READY\n\
         sleep 300\n"
    );
    let vm = session.define(&guest::merged(
        guest::definition("services-target", &script, &session.host.rootfs),
        json!({
            "kind": "persistent",
            "network": {"network": network, "address": guest_ip, "mac": "02:fc:00:00:00:22"},
        }),
    ))?;
    session.action(&vm, "start")?;
    session.wait_console(&vm, "SERVICES_READY", LONG)?;
    let base_port = 22000 + (std::process::id() % 10000) as u16;
    let tcp_port = pick_tcp_port(base_port)?;
    let udp_port = pick_udp_port(tcp_port + 1)?;
    let tcp = create_map(session, "acc-tcp", "tcp", tcp_port, 9001)?;
    let udp = create_map(session, "acc-udp", "udp", udp_port, 9003)?;
    session.put(
        &format!("/v1/vms/{vm}/services"),
        &json!({
            "services": [
                {"service_map_id": tcp.0, "route_id": tcp.1},
                {"service_map_id": udp.0, "route_id": udp.1},
            ],
        }),
    )?;
    for id in [&tcp.0, &udp.0] {
        wait_ready(session, id)?;
    }
    tcp_roundtrip((Ipv4Addr::LOCALHOST, tcp_port).into(), b"tcp-service-ok")?;
    udp_roundtrip((Ipv4Addr::LOCALHOST, udp_port).into(), b"udp-service-ok")?;
    let table_prefix = vm_table_prefix(&vm);
    let rules = checked_text(
        "nft",
        &["list", "table", "inet", &format!("{table_prefix}services")],
    )?;
    ensure(
        rules.contains("tproxy ip to")
            && rules.contains("socket mark")
            && rules.contains("goto denied_out"),
        || format!("missing TPROXY/guard rules in {table_prefix}services:\n{rules}"),
    )?;
    let unpublished =
        TcpStream::connect_timeout(&SocketAddr::from((guest_ip, 9002)), Duration::from_secs(2));
    ensure(unpublished.is_err(), || {
        "unpublished guest TCP port 9002 accepted a direct connection".into()
    })?;
    session.put(&format!("/v1/vms/{vm}/services"), &json!({"services": []}))?;
    session.action(&vm, "stop")?;
    session.wait_state(&vm, "stopped", LONG)?;
    session.delete(&format!("/v1/vms/{vm}"))?;
    for id in [&tcp.0, &udp.0] {
        let rev = session.get(&format!("/v1/service-maps/{id}"))?["revision"]
            .as_u64()
            .ok_or_else(|| anyhow::anyhow!("service map {id} missing revision"))?;
        session.delete(&format!("/v1/service-maps/{id}?revision={rev}"))?;
    }
    wait::condition("nft tables removed after service teardown", LONG, || {
        let tables = checked_text("nft", &["list", "tables"])?;
        Ok(!tables.contains(&table_prefix))
    })?;
    let routes = checked_text(
        "ip",
        &[
            "route",
            "show",
            "table",
            &session.slot.route_table.to_string(),
        ],
    )?;
    ensure(!routes.contains(&guest_ip.to_string()), || {
        format!("guest route {guest_ip} remained after teardown:\n{routes}")
    })
}

fn create_map(
    session: &Session<'_>,
    alias: &str,
    mode: &str,
    host_port: u16,
    guest_port: u16,
) -> anyhow::Result<(String, String)> {
    let created = session.post(
        "/v1/service-maps",
        &json!({
            "definition": {
                "alias": alias,
                "enabled": true,
                "listener": {"mode": mode, "bind": {"address": "127.0.0.1", "port": host_port}},
                "routes": [{"name": mode, "guest_port": guest_port, "guest_family": "ipv4"}],
            },
        }),
    )?;
    let id = str_field(&created, "id")?;
    let route = created["definition"]["routes"][0]["id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("service map {alias} missing route id: {created}"))?;
    Ok((id, route))
}

fn wait_ready(session: &Session<'_>, id: &str) -> anyhow::Result<()> {
    wait::condition(&format!("service map {id} ready"), LONG, || {
        let status = session.get(&format!("/v1/service-maps/{id}/status"))?;
        if status["state"] == "error" {
            anyhow::bail!("service map {id} entered error: {status}");
        }
        Ok(status["state"] == "ready")
    })
}

fn tcp_roundtrip(address: SocketAddr, payload: &[u8]) -> anyhow::Result<()> {
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(5))?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    stream.write_all(payload)?;
    stream.shutdown(Shutdown::Write)?;
    let mut reply = Vec::new();
    stream.take(4096).read_to_end(&mut reply)?;
    ensure(reply == payload, || {
        format!("TCP service {address} echoed {reply:?}")
    })
}

fn udp_roundtrip(address: SocketAddr, payload: &[u8]) -> anyhow::Result<()> {
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    socket.send_to(payload, address)?;
    let mut reply = [0u8; 2048];
    let (length, _) = socket.recv_from(&mut reply)?;
    ensure(&reply[..length] == payload, || {
        format!("UDP service {address} echoed {:?}", &reply[..length])
    })
}

fn pick_tcp_port(start: u16) -> anyhow::Result<u16> {
    for port in start..=59990 {
        if TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok() {
            return Ok(port);
        }
    }
    anyhow::bail!("no free TCP port in {start}..=59990")
}

fn pick_udp_port(start: u16) -> anyhow::Result<u16> {
    for port in start..=59990 {
        if UdpSocket::bind((Ipv4Addr::LOCALHOST, port)).is_ok() {
            return Ok(port);
        }
    }
    anyhow::bail!("no free UDP port in {start}..=59990")
}

fn vm_table_prefix(vm: &str) -> String {
    let hex: String = vm.chars().filter(|ch| *ch != '-').take(10).collect();
    format!("fm{hex}")
}

fn checked_text(program: &str, arguments: &[&str]) -> anyhow::Result<String> {
    let mut command = Command::new(program);
    command.args(arguments);
    let output = process::checked(&mut command, Duration::from_secs(10))?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn str_field(value: &Value, field: &str) -> anyhow::Result<String> {
    value[field]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("missing {field} in {value}"))
}
