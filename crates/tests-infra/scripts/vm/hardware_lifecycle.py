"""Stable client ports and fresh authority across live egress and VM lifecycle changes."""
import copy

from .harness import wait_for
from .ipv6_snapshot import cleanup
from .hardware_bluetooth_cases import client
from .hardware_fixture import ADDRESSES
from .hardware_usb_cases import selected
from .hardware_usbmux import UDIDS
from .hardware_snapshot import verify as snapshot_authority
from .service_maps_fixture import free_port


def verify(guest, phone, sensor, peer):
    harness = guest.harness
    original = guest.status()["endpoints"]
    device = selected(guest, UDIDS[0])
    assert guest.call({"kind": "stream-open", "name": "lifecycle", "device": device})["ok"]
    _egress(guest, original, peer)
    assert guest.call({"kind": "stream-exchange", "name": "lifecycle"})["ok"], "ordinary egress edit closed hardware"
    with guest.owner():
        harness.action(guest.vm, "pause")
        harness.action(guest.vm, "resume")
    wait_for("Hardware after pause/resume", guest.ready)
    assert guest.call({"kind": "stream-exchange", "name": "lifecycle"}).get("ok") is False, "pause retained old hardware session"
    guest.call({"kind": "stream-close", "name": "lifecycle"})
    _ports(guest, original)
    _available(guest)
    _open_session(guest, "before-recovery")
    harness.server.kill()
    harness.server.wait(timeout=15)
    harness.server = None
    harness.start_server()
    wait_for("Hardware after daemon recovery", guest.ready)
    _dead_session(guest, "before-recovery")
    _ports(guest, original)
    _available(guest)
    assert guest.call({"kind": "identity"})["token"] == guest.boot
    _open_session(guest, "before-snapshot")
    with guest.owner():
        harness.action(guest.vm, "pause")
        snapshot = harness.request("POST", f"/v1/vms/{guest.vm}/snapshots", {"alias": "hardware-live"})
    try:
        with guest.owner():
            harness.action(guest.vm, "stop")
            snapshot_authority(guest, snapshot["id"], original)
            harness.request("POST", f"/v1/vms/{guest.vm}/snapshots/restore", {"snapshot_id": snapshot["id"]})
            harness.action(guest.vm, "resume")
        wait_for("Hardware after snapshot restore", guest.ready)
        _dead_session(guest, "before-snapshot")
        _ports(guest, original)
        _available(guest)
        assert guest.call({"kind": "identity"})["token"] == guest.boot
    finally:
        with guest.owner():
            cleanup(("delete Hardware snapshot", lambda:
                harness.request("DELETE", f"/v1/snapshots/{snapshot['id']}")))
    with guest.owner():
        harness.action(guest.vm, "stop")
        harness.action(guest.vm, "start")
    wait_for("Hardware after VM restart", guest.ready)
    guest.boot = guest.call({"kind": "identity"})["token"]
    _ports(guest, original)
    guest.call({"kind": "configure", "endpoints": original})
    _available(guest)
    guest.grants([])
    guest.grants([(phone, "ios-device"), (sensor, "device")])
    _ports(guest, original)
    _available(guest)


def _open_session(guest, name):
    device = selected(guest, UDIDS[0])
    assert guest.call({"kind": "stream-open", "name": name, "device": device})["ok"]
    assert guest.call({"kind": "stream-exchange", "name": name})["ok"]


def _dead_session(guest, name):
    assert guest.call({"kind": "stream-exchange", "name": name}).get("ok") is False, "lifecycle retained old session"
    guest.call({"kind": "stream-close", "name": name})


def _ports(guest, expected):
    assert guest.status()["endpoints"] == expected, "copied hardware connection settings changed"


def _available(guest):
    wait_for("current USB grant", lambda: len(guest.call({"kind": "usb", "message": {"MessageType": "ListDevices"}}).get("DeviceList", [])) == 1, 20)
    assert selected(guest, UDIDS[0]) > 0
    result = client(guest, "scan", "--expect", ADDRESSES[0])
    assert result["code"] == 0, result


def _egress(guest, endpoints, peer):
    harness = guest.harness
    network_path = f"/v1/networks/{guest.network['id']}"
    original_network = harness.request("GET", network_path)
    updated_network = {key: value for key, value in original_network.items() if key != "id"}
    updated_network["policy"] = {"mode": "firemage-only"}
    harness.request("PUT", network_path, updated_network)
    tunnel = {"connection": {"route": {"mode": "direct"}}, "name": "ordinary", "listen_port": free_port(), "target_host": "127.0.0.1",
              "target_port": guest.fixture.denied_port, "allowed_ips": ["127.0.0.1/32"]}
    policy = harness.request("POST", "/v1/egress/policies", {
        "alias": "hardware-union", "policy": {"tunnels": [tunnel]}})
    path = f"/v1/vms/{guest.vm}/egress-policy"
    try:
        harness.request("PUT", path, {"policy_id": policy["id"]})
        assert guest.call({"kind": "tcp-open", "name": "ordinary", "host": "gateway.firemage.internal", "port": tunnel["listen_port"]})["ok"]
        for target in (guest, peer):
            harness.action(target.vm, "refresh")
            for stream in ("lifecycle", "ordinary"):
                assert guest.call({"kind": "stream-exchange", "name": stream})["ok"], "Refresh interrupted a healthy stream"
        assert guest.call({"kind": "identity"})["token"] == guest.boot
        conflict = copy.deepcopy(policy["policy"])
        conflict["tunnels"][0]["listen_port"] = endpoints["usbmuxd"]
        try:
            harness.request("PUT", f"/v1/egress/policies/{policy['id']}", {"alias": policy["alias"], "revision": policy["revision"], "policy": conflict})
        except AssertionError as error:
            assert "hardware" in str(error).lower() or "reserved" in str(error).lower(), error
        else:
            raise AssertionError("egress update reused reserved hardware port")
        stored = harness.request("GET", f"/v1/egress/policies/{policy['id']}")
        assert stored["revision"] == policy["revision"] and stored["policy"] == policy["policy"], "rejected collision changed policy"
        _ports(guest, endpoints)
        assert guest.call({"kind": "stream-exchange", "name": "lifecycle"})["ok"]
    finally:
        harness.request("PUT", path, {"policy_id": None})
        assert guest.call({"kind": "stream-exchange", "name": "ordinary"}).get("ok") is False, "removed egress retained an ordinary stream"
        guest.call({"kind": "stream-close", "name": "ordinary"})
        assert guest.call({"kind": "stream-exchange", "name": "lifecycle"})["ok"], "ordinary egress removal revoked Hardware"
        harness.request("DELETE", f"/v1/egress/policies/{policy['id']}")
        harness.request("PUT", network_path, {key: value for key, value in original_network.items() if key != "id"})
