"""Actual btleplug discovery/GATT, temporary authority and pending-call revocation."""
import concurrent.futures

from .harness import wait_for
from .hardware_fixture import ADDRESSES
from .hardware_bluetooth_security import client, denied, forbidden, shared_control, host_connection, stale_connection
from .hardware_bluetooth_epoch import verify as owner_pending


def verify(first, second, phones):
    fixture, harness = first.fixture, first.harness
    assert not any(fixture.control({"op": "status"})["discovering"]), "inventory started discovery"
    scan = harness.request("POST", "/v1/hardware/discovery", {})
    try:
        paired = fixture.enroll(lambda value: value.get("address") == ADDRESSES[0], "paired-sensor")
        temporary = fixture.enroll(lambda value: value.get("address") == ADDRESSES[1], "temporary-sensor")
    finally:
        harness.request("DELETE", f"/v1/hardware/discovery/{scan['id']}")
    assert paired["lifetime"] == "durable" and temporary["lifetime"] == "temporary"
    first.grants([(phones[0], "ios-device"), (paired, "observe")])
    second.grants([(phones[1], "ios-device"), (temporary, "device")])
    for guest, address in ((first, ADDRESSES[0]), (second, ADDRESSES[1])):
        result = client(guest, "scan", "--expect", address)
        assert result["code"] == 0, result
        assert guest.call({"kind": "dbus-auth"})["rejected"], "guest forged frontend identity"
    before = fixture.control({"op": "status"})["counters"]
    denied(client(first, "read", "--address", ADDRESSES[0]))
    denied(client(first, "read", "--address", ADDRESSES[1]))
    after = fixture.control({"op": "status"})["counters"]
    for key in ("1.Connect", "1.ReadValue", "2.Connect", "2.ReadValue"):
        assert before.get(key, 0) == after.get(key, 0), f"denied Bluetooth operation reached host: {key}"
    first.grants([(phones[0], "ios-device"), (paired, "device")])
    for guest, address, initial in ((first, ADDRESSES[0], "2a"), (second, ADDRESSES[1], "2b")):
        result = client(guest, "exercise", "--address", address, "--expect-read", initial, "--write", "314159")
        assert result["code"] == 0, result
    forbidden(first, second)
    shared_control(first, second, phones, paired, temporary)
    host_connection(first)
    stale_connection(first)
    _revoke_pending(first, paired, phones[0])
    fixture.control({"op": "recreate", "device": 2})
    wait_for("temporary Bluetooth grant expiry", lambda: any(
        device["id"] == temporary["id"] and device["state"] == "expired" for device in second.status()["devices"]), 20)
    before = fixture.control({"op": "status"})["counters"]
    denied(client(second, "read", "--address", ADDRESSES[1]), transport_unavailable=True)
    assert fixture.control({"op": "status"})["counters"].get("2.ReadValue", 0) == before.get("2.ReadValue", 0)
    first.grants([(phones[0], "ios-device"), (paired, "device")])
    owner_pending(first)
    ports = first.status()["endpoints"]
    fixture.control({"op": "restart-owner"})
    wait_for("durable Bluetooth re-observation", lambda: any(
        device["id"] == paired["id"] and device["state"] == "present" for device in first.status()["devices"]), 20)
    assert first.status()["endpoints"] == ports
    result = client(first, "scan", "--expect", ADDRESSES[0])
    assert result["code"] == 0, result
    counts = fixture.control({"op": "status"})["counters"]
    for operation in ("Pair", "RemoveDevice", "SetPowered", "AcquireNotify", "AcquireWrite"):
        assert all(count == 0 for key, count in counts.items() if key.endswith("." + operation)), counts
    second.grants([(phones[1], "ios-device")])
    return paired


def _revoke_pending(guest, sensor, phone):
    fixture = guest.fixture
    baseline = fixture.control({"op": "status"})["counters"].get("1.ReadValue", 0)
    fixture.control({"op": "delay", "device": 1, "milliseconds": 5000})
    try:
        with concurrent.futures.ThreadPoolExecutor(max_workers=1) as executor:
            request = executor.submit(client, guest, "read", "--address", ADDRESSES[0])
            wait_for("pending host Bluetooth read", lambda: fixture.control({"op": "status"})["counters"].get("1.ReadValue", 0) > baseline, 15)
            guest.grants([(phone, "ios-device")])
            result = request.result(timeout=35)
            denied(result)
            before = fixture.control({"op": "status"})["counters"].get("1.ReadValue", 0)
            denied(client(guest, "read", "--address", ADDRESSES[0]), transport_unavailable=True)
            assert fixture.control({"op": "status"})["counters"].get("1.ReadValue", 0) == before
    finally:
        fixture.control({"op": "delay", "device": 1, "milliseconds": 0})
