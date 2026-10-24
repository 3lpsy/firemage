"""Fail-closed IPv6 recovery, stale UDP socket isolation, and snapshot neighbors."""
import copy
import errno
import socket
import time

from .harness import wait_for
from .ipv6 import command
from .ipv6_clients import datagram, decoded
from .ipv6_cases import identity
from .ipv6_snapshot import cleanup, cross_vm_legacy, restored_identity
from .network_monitor import summary
from .security import socket_process


def recovery(guests):
    harness, fixture = guests[0].harness, guests[0].fixture
    before = {guest.vm: identity(guest) for guest in guests}
    counters = {guest.vm: summary(harness, guest.vm) for guest in guests}
    sockets = {guest.vm: harness.data / "jailer" / "firecracker" / guest.vm / "root" / "api.sock" for guest in guests}
    processes = {guest.vm: socket_process(sockets[guest.vm]) for guest in guests}
    service = guests[0].add("udp", 10053)
    client = datagram(service["host"], service["port"], b"stale-udp-socket")
    try:
        armed = guests[0].call({"kind": "udp-arm", "family": "ipv6"})
        assert armed["ok"], armed
        gateway, port = armed["peer"][:2]
        harness.server.kill()
        harness.server.wait(timeout=15)
        harness.server = None
        with socket.socket(socket.AF_INET6, socket.SOCK_DGRAM) as impostor:
            impostor.setsockopt(socket.IPPROTO_IPV6, 75, 1)  # IPV6_TRANSPARENT
            impostor.setsockopt(socket.SOL_SOCKET, getattr(socket, "SO_MARK", 36), 0)
            def bind():
                try:
                    impostor.bind((gateway, port))
                    return True
                except OSError as error:
                    assert error.errno == errno.EADDRINUSE, error
                    return False
            wait_for("reuse old IPv6 service source port", bind, timeout=10)
            impostor.settimeout(0.2)
            deadline = time.monotonic() + 35
            while time.monotonic() < deadline:
                try:
                    payload = impostor.recv(65535)
                    raise AssertionError(f"stale IPv6 service lease reached an unmarked replacement socket: {len(payload)} bytes")
                except TimeoutError:
                    pass
        harness.start_server()
        for guest in guests:
            wait_for("recovered IPv6 service", guest.ready)
            assert identity(guest)["token"] == before[guest.vm]["token"], "daemon recovery rebooted guest"
            assert socket_process(sockets[guest.vm]) == processes[guest.vm]
        probe = guests[0].call({"kind": "udp-probe"})
        assert probe["sent"] >= 300 and probe["error"] is None, probe
        datagram(service["host"], service["port"], b"recovered-ipv6-lease").close()
    finally:
        client.close()
        if harness.server is None:
            harness.start_server()
        guests[0].remove(service["id"])
    for guest in guests:
        _pending_repair(guest)
        _snapshot(guest)
        current = summary(harness, guest.vm)
        assert current["denied_packets"] >= counters[guest.vm]["denied_packets"], current
    print("PASS IPv6 recovery: SIGKILL, wrong socket mark, same VMM, pending repair and snapshot neighbors", flush=True)


def _pending_repair(guest):
    harness = guest.harness
    guest.policy({"mode": "firemage-only"})
    catalog = harness.request("POST", "/v1/egress/policies", {
        "alias": f"ipv6-recovery-{guest.vm[:8]}", "policy": guest.fixture.policy()})
    path = f"/v1/vms/{guest.vm}/egress-policy"
    harness.request("PUT", path, {"policy_id": catalog["id"]})
    marker = harness.data / "egress-pending" / guest.vm
    marker.parent.mkdir(mode=0o700, exist_ok=True)
    marker.write_text("")
    marker.chmod(0o600)
    tap = "fm" + guest.vm.replace("-", "")[:10]
    command("ip", "link", "set", tap, "down")
    harness.request("PUT", path, {"policy_id": catalog["id"]})
    assert not marker.exists(), "same IPv6 egress binding did not clear recovery marker"
    wait_for("repaired IPv6 network", guest.ready)
    assert decoded(guest.call({"kind": "tcp", "host": guest.fixture.gateway6, "port": 19091})) == b"ipv6-probe"
    if guest.attachment.get("address"):
        assert decoded(guest.call({"kind": "tcp", "host": guest.fixture.gateway4, "port": 19090})) == b"ipv6-probe"
    harness.request("PUT", path, {"policy_id": None})
    harness.request("DELETE", f"/v1/egress/policies/{catalog['id']}")
    guest.policy({"mode": "isolated"})


def _snapshot(guest):
    harness = guest.harness
    guest.policy({"mode": "firemage-only"})
    before = identity(guest)
    harness.action(guest.vm, "pause")
    saved = harness.request("POST", f"/v1/vms/{guest.vm}/snapshots", {"alias": f"ipv6-{guest.vm[:8]}"})
    try:
        harness.action(guest.vm, "stop")
        _incompatible_restore(guest, saved["id"])
        _failed_restore(guest, saved["id"])
        cross_vm_legacy(guest, saved["id"], before)
        harness.request("POST", f"/v1/vms/{guest.vm}/snapshots/restore", {"snapshot_id": saved["id"]})
        assert harness.request("GET", f"/v1/vms/{guest.vm}")["state"] == "paused"
        harness.action(guest.vm, "resume")
        wait_for("restored IPv6 guest", guest.ready)
        restored_identity(guest, before)
    finally:
        cleanup(("delete snapshot", lambda: harness.request("DELETE", f"/v1/snapshots/{saved['id']}")),
                ("restore isolated policy", lambda: guest.policy({"mode": "isolated"})))


def _incompatible_restore(guest, snapshot):
    harness = guest.harness
    original = harness.request("GET", f"/v1/vms/{guest.vm}")["spec"]
    name = f"v6-restore-mismatch-{guest.vm[:8]}"
    guest.fixture.network(name, not bool(guest.attachment.get("address")))
    changed = copy.deepcopy(original)
    changed["metadata"] = None
    changed["network"] = harness.request("GET", f"/v1/networks/{name}/suggestion")
    changed["network"]["address6"] = guest.attachment["address6"]
    changed["network"]["mac"] = guest.attachment["mac"]
    try:
        harness.request("PUT", f"/v1/vms/{guest.vm}", changed)
        try:
            harness.request("POST", f"/v1/vms/{guest.vm}/snapshots/restore", {"snapshot_id": snapshot})
        except AssertionError as error:
            assert "snapshot guest IP or MAC differs" in str(error), error
        else:
            raise AssertionError("snapshot restored with a different enabled address family")
        assert harness.request("GET", f"/v1/vms/{guest.vm}")["state"] == "stopped"
        _clean_network(guest)
    finally:
        cleanup(("restore source definition", lambda: harness.request("PUT", f"/v1/vms/{guest.vm}", original)),
                ("delete alternate network", lambda: harness.request("DELETE", f"/v1/networks/{name}")))


def _failed_restore(guest, snapshot):
    harness, fixture = guest.harness, guest.fixture
    original = harness.request("GET", f"/v1/vms/{guest.vm}")["spec"]
    with socket.socket(socket.AF_INET6, socket.SOCK_STREAM) as conflict:
        conflict.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 1)
        conflict.bind((fixture.gateway6, 0))
        conflict.listen()
        changed = copy.deepcopy(original)
        changed["egress"] = {"tunnels": [{"connection": {"route": {"mode": "direct"}}, "name": "restore-conflict", "listen_port": conflict.getsockname()[1],
            "target_host": fixture.host6, "target_port": fixture.echo_port, "allowed_ips": [f"{fixture.host6}/128"]}]}
        try:
            harness.request("PUT", f"/v1/vms/{guest.vm}", changed)
            try:
                harness.request("POST", f"/v1/vms/{guest.vm}/snapshots/restore", {"snapshot_id": snapshot})
            except AssertionError as error:
                assert "in use" in str(error).lower() or "bind" in str(error).lower(), error
            else:
                raise AssertionError("snapshot restore ignored an occupied IPv6 egress listener")
            assert harness.request("GET", f"/v1/vms/{guest.vm}")["state"] in ("stopped", "failed")
            _clean_network(guest)
        finally:
            cleanup(("restore source definition", lambda: harness.request("PUT", f"/v1/vms/{guest.vm}", original)))


def _clean_network(guest):
    tap = "fm" + guest.vm.replace("-", "")[:10]
    assert tap not in command("ip", "-j", "link").stdout, "failed restore retained its TAP"
    assert tap not in command("nft", "-j", "list", "tables").stdout, "failed restore retained its firewall"
