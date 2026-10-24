"""IPv6-only and dual-stack VM policy, egress, monitoring and bootstrap acceptance."""
import ipaddress
import json
from pathlib import Path

from .ipv6 import command
from .ipv6_clients import Guest, decoded
from .network_monitor import await_rows, download, events, parse_pcap, summary
from .logs import preserve as preserve_logs
from .service_maps_model import toml


def gateway_neighbors(guest, state):
    gateways = {guest.fixture.gateway6}
    if guest.attachment.get("address"):
        gateways.add(guest.fixture.gateway4)
    rows = [row for row in state["neighbors"] if row["address"] in gateways]
    assert len(rows) == len(gateways) and {row["address"] for row in rows} == gateways, state
    assert all(row["state"] == 0x80 for row in rows), state
    return {row["address"]: row["mac"] for row in rows}


def identity(guest):
    fixture, attachment = guest.fixture, guest.attachment
    result = guest.call({"kind": "identity"})
    assert result["ok"], result
    state = result["network"]
    addresses = {row["address"]: row for row in state["addresses"]}
    assert addresses[attachment["address6"]]["prefix"] == 128, state
    if attachment.get("address"):
        assert addresses[attachment["address"]]["prefix"] == 24, state
    else:
        assert not any(ipaddress.ip_address(address).version == 4 for address in addresses), state
    assert state["mac"] == attachment["mac"], state
    assert state["hostname"] == [fixture.gateway4 if attachment.get("address") else fixture.gateway6], state
    assert set(state["controls"].values()) == {"0"}, state
    assert any(row["prefix"] == 0 and row["gateway"] == fixture.gateway6 for row in state["routes"]), state
    assert any(row["prefix"] == 128 and row["destination"] == fixture.gateway6 for row in state["routes"]), state
    tap = "fm" + guest.vm.replace("-", "")[:10]
    host_mac = Path(f"/sys/class/net/{tap}/address").read_text().strip()
    assert set(gateway_neighbors(guest, state).values()) == {host_mac}, state
    host_neighbors = json.loads(command("ip", "-j", "-6", "neigh", "show", "dev", tap).stdout)
    assert any(row["dst"] == attachment["address6"] and row["lladdr"] == attachment["mac"]
               and "PERMANENT" in row["state"] for row in host_neighbors), host_neighbors
    return result


def egress(guest):
    fixture = guest.fixture
    guest.policy({"mode": "firemage-only"})
    gateways = [fixture.gateway6] + ([fixture.gateway4] if guest.attachment.get("address") else [])
    for gateway in gateways:
        for host in (fixture.host4, fixture.host6):
            for tls, port in ((False, fixture.port), (True, fixture.tls_port)):
                action = {"kind": "proxy", "gateway": gateway, "host": host, "port": port, "tls": tls}
                allowed = guest.call(action)
                assert allowed.get("status") == 200 and decoded(allowed) == b"ipv6-origin-ok", (action, allowed)
                denied = guest.call({**action, "path": "/denied"})
                assert denied.get("ok") and denied.get("status") == 403, (action, denied)
        for port in (19090, 19091):
            assert decoded(guest.call({"kind": "tcp", "host": gateway, "port": port})) == b"ipv6-probe"
    for host in (fixture.host6, fixture.origin6):
        assert not guest.call({"kind": "tcp", "host": host, "port": fixture.echo_port})["ok"], "raw egress bypassed proxy policy"
    status = guest.harness.request("GET", f"/v1/vms/{guest.vm}/egress")
    assert status["active"] and fixture.gateway6 in json.dumps(status), status
    rows = await_rows(guest.harness, guest.vm, "IPv6 proxy monitoring", lambda row: row.get("src") == guest.attachment["address6"], kind="http")
    assert "ipv6-fixture-credential" not in json.dumps(rows), rows
    assert any(row["verdict"] == "allowed" for row in rows), rows


def policies(guest, peer):
    fixture = guest.fixture
    guest.policy({"mode": "isolated"})
    for host in (fixture.host6, fixture.origin6, peer.attachment["address6"]):
        assert not guest.call({"kind": "tcp", "host": host, "port": fixture.echo_port if host != peer.attachment["address6"] else 10022})["ok"]
    target = {"mode": "host-only", "address6": fixture.host6}
    if guest.attachment.get("address"):
        target["address"] = fixture.host4
    guest.policy(target)
    assert decoded(guest.call({"kind": "tcp", "host": fixture.host6, "port": fixture.echo_port})) == b"ipv6-probe"
    assert not guest.call({"kind": "tcp", "host": fixture.origin6, "port": fixture.echo_port})["ok"]
    if guest.attachment.get("address"):
        assert decoded(guest.call({"kind": "tcp", "host": fixture.host4, "port": fixture.echo_port})) == b"ipv6-probe"
        guest.policy({"mode": "host-only", "address": fixture.host4})
        assert not guest.call({"kind": "tcp", "host": fixture.host6, "port": fixture.echo_port})["ok"], "IPv4 host-only grant leaked to IPv6"
    guest.policy({"mode": "unrestricted"})
    assert decoded(guest.call({"kind": "tcp", "host": fixture.origin6, "port": fixture.echo_port})) == b"ipv6-probe"
    assert guest.call({"kind": "stream-open", "name": "raw-live", "host": fixture.origin6,
                       "port": fixture.echo_port})["ok"]
    for host in (fixture.origin6, fixture.host_ptb6):
        transfer = guest.call({"kind": "bulk", "host": host, "port": fixture.bulk_port})
        assert transfer["ok"] and transfer["bytes"] == 1024 * 1024 and transfer["mtu"] == 1280, transfer
    assert not guest.call({"kind": "tcp", "host": peer.attachment["address6"], "port": 10022})["ok"], "isolated peer accepted lateral connection"
    guest.policy({"mode": "isolated"})
    try:
        assert not guest.call({"kind": "stream-exchange", "name": "raw-live"})["ok"], "live policy tightening retained raw IPv6 flow"
    finally:
        assert guest.call({"kind": "stream-close", "name": "raw-live"})["ok"]


def metadata(guest, dual):
    harness = guest.harness
    if dual:
        initial = guest.call({"kind": "metadata"})
        assert initial == {"ok": True, "value": "initial"}, initial
        harness.request("POST", f"/v1/vms/{guest.vm}/actions", {"action": "metadata", "value": {"fixture": "updated"}})
        assert guest.call({"kind": "metadata"}) == {"ok": True, "value": "updated"}
        return
    spec = harness.request("GET", f"/v1/vms/{guest.vm}")["spec"]
    invalid = {**spec, "name": "invalid-ipv6-metadata", "metadata": {"fixture": "invalid"}}
    for path, body in (("/v1/vms", invalid),
                        (f"/v1/vms/{guest.vm}/actions", {"action": "metadata", "value": {"fixture": "invalid"}})):
        try:
            harness.request("POST", path, body)
        except AssertionError as error:
            assert "Native MMDS requires IPv4" in str(error), error
        else:
            raise AssertionError("IPv6-only native MMDS was accepted")
    assert harness.request("GET", f"/v1/vms/{guest.vm}")["state"] == "running"
    document = 'version=1\n[vm]\n' + toml({"name": "invalid-v6-import", "network": {
                                            **guest.attachment, "network": guest.network["name"]},
                                            "metadata": {"fixture": "invalid"}})
    _reject_metadata(harness, "/v1/vm-config/import", {"toml": document})
    job = harness.define("invalid-v6-run-metadata", "exit 0\n", kind="job",
        network=harness.request("GET", f"/v1/networks/{guest.network['name']}/suggestion"))
    try:
        _reject_metadata(harness, f"/v1/vms/{job}/actions", {
            "action": "start", "overrides": {"metadata": {"fixture": "invalid"}}})
        assert harness.request("GET", f"/v1/vms/{job}")["state"] == "defined"
        assert "fm" + job.replace("-", "")[:10] not in command("ip", "-j", "link").stdout
    finally:
        harness.request("DELETE", f"/v1/vms/{job}")


def _reject_metadata(harness, path, body):
    try:
        harness.request("POST", path, body)
    except AssertionError as error:
        assert "Native MMDS requires IPv4" in str(error), error
    else:
        raise AssertionError("IPv6-only metadata passed an import/run admission path")


def verify(harness, fixture):
    from .ipv6_recovery import recovery
    from .ipv6_security import security, verify_incoming_errors
    from .ipv6_services import services
    from .ipv6_proxy_cases import proxy_cases
    from .ipv6_security_evidence import write_acceptance_report
    guests, report = [], {"scenarios": []}
    try:
        for dual in (False, True):
            guest = Guest(harness, fixture, "ipv6-dual" if dual else "ipv6-only", dual)
            guests.append(guest)
            guest.start()
            before = identity(guest)
            harness.request("PATCH", f"/v1/vms/{guest.vm}/monitoring", {"network": True, "level": "pcap"})
            assert identity(guest)["token"] == before["token"], "monitor enable restarted guest"
            report[guest.vm] = before
            metadata(guest, dual)
            egress(guest)
            guest.policy({"mode": "isolated"})
        proxy_cases(guests)
        for guest, peer in (guests, list(reversed(guests))):
            policies(guest, peer)
            services(guest)
            security(guest, peer)
            marker = identity(guest)["token"]
            harness.request("PATCH", f"/v1/vms/{guest.vm}/monitoring", {"network": False, "level": "metadata"})
            verify_incoming_errors(guest)
            harness.request("PATCH", f"/v1/vms/{guest.vm}/monitoring", {"network": True, "level": "pcap"})
            assert identity(guest)["token"] == marker, "ICMP evidence drain restarted guest"
            report["scenarios"].append({"vm": guest.vm, "dual_stack": bool(guest.attachment.get("address")),
                "bootstrap": True, "policies": True, "routed_pmtu": True, "services": True, "negative_packets": True})
        recovery(guests)
        for guest in guests:
            marker = identity(guest)["token"]
            before = summary(harness, guest.vm)
            harness.request("PATCH", f"/v1/vms/{guest.vm}/monitoring", {"network": False, "level": "metadata"})
            assert identity(guest)["token"] == marker
            assert parse_pcap(download(harness, f"/v1/vms/{guest.vm}/network/pcap")) > 0
            assert summary(harness, guest.vm)["denied_packets"] >= before["denied_packets"]
            report[guest.vm]["summary"] = summary(harness, guest.vm)
            report[guest.vm]["events"] = events(harness, guest.vm, limit=1000)
        from .ipv6_collisions import verify as collisions
        collisions(guests)
        report["complete"] = True
    finally:
        report["dns_queries"] = fixture.dns.server.queries[-100:]
        for guest in guests:
            evidence = report.setdefault(guest.vm, {})
            evidence["incoming_icmp_probes"] = getattr(guest, "incoming_icmp_probes", [])
            if "events" not in evidence:
                try:
                    evidence["events"] = events(harness, guest.vm, kind="http", limit=100)
                except Exception as error:
                    evidence["events_error"] = str(error)[:2000]
        preserve_logs(harness.data, harness.results)
        write_acceptance_report(report, guests, harness.results / "ipv6-acceptance.json")
        errors = []
        for guest in reversed(guests):
            try:
                guest.close()
            except Exception as error:
                errors.append(str(error))
        tables = command("nft", "-j", "list", "tables").stdout
        links = command("ip", "-j", "link").stdout
        for guest in guests:
            tap = "fm" + guest.vm.replace("-", "")[:10]
            assert tap not in tables and tap not in links, f"IPv6 VM network resources leaked: {tap}"
        assert not errors, errors
    print("PASS IPv6-only and dual-stack: bootstrap, policies, PMTU, proxies, services, monitoring and recovery", flush=True)
