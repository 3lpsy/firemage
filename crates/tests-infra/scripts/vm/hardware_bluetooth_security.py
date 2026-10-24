"""Guest-originated forbidden BlueZ requests and VM-scoped GATT values/control."""
import contextlib
import json

from .harness import wait_for
from .hardware_fixture import ADDRESSES


def client(guest, *arguments):
    value = guest.call({"kind": "ble", "arguments": list(arguments)})
    assert isinstance(value, dict) and type(value.get("code")) is int, value
    assert isinstance(value.get("output"), str) and isinstance(value.get("error"), str), value
    return value


def denied(value, *, transport_unavailable=False):
    assert value["code"] in (1, 124), value
    if value["code"] == 124:
        assert transport_unavailable and value["error"] == "Bluetooth client deadline exceeded after 20 seconds\n", value


def result(value):
    assert value.get("code") == 0, value
    return json.loads(value["output"].splitlines()[-1])


def unchanged(fixture, before, methods):
    after = fixture.control({"op": "status"})["counters"]
    keys = set(before) | set(after)
    for key in keys:
        if key.split(".", 1)[-1] in methods:
            assert before.get(key, 0) == after.get(key, 0), f"denied request reached host: {key}"


@contextlib.contextmanager
def job(guest, name, arguments, marker):
    started = guest.call({"kind": "ble-start", "name": name, "arguments": arguments})
    assert started.get("started") is True, started
    try:
        def status():
            state = guest.call({"kind": "ble-status", "name": name})
            assert "code" in state and isinstance(state.get("output"), str), state
            return state
        def ready():
            state = status()
            assert state["code"] is None or state["code"] == 0, state
            return state if marker in state["output"] else None
        wait_for("BLE client readiness", ready, 15)
        yield status
    finally:
        guest.call({"kind": "ble-stop", "name": name})


def forbidden(first, second):
    paths = [result(client(guest, "catalog", "--address", address))
             for guest, address in ((first, ADDRESSES[0]), (second, ADDRESSES[1]))]
    before = first.fixture.control({"op": "status"})["counters"]
    for index, guest in enumerate((first, second)):
        foreign = paths[1 - index]
        evidence = result(client(guest, "forbidden", "--address", ADDRESSES[index],
            "--foreign-device", foreign["device"], "--foreign-characteristic", foreign["characteristic"]))
        assert len(evidence["denied"]) == 12 and evidence["fd_capabilities_absent"], evidence
    unchanged(first.fixture, before, {"Pair", "RemoveDevice", "SetPowered", "AcquireNotify", "AcquireWrite",
                                     "Connect", "ReadValue", "WriteValue", "StartNotify"})


def shared_control(first, second, phones, paired, temporary):
    fixture = first.fixture
    first.grants([(phones[0], "ios-device"), (paired, "device")])
    second.grants([(phones[1], "ios-device"), (paired, "device"), (temporary, "device")])
    try:
        with job(first, "controller", ["subscribe", "--address", ADDRESSES[0], "--milliseconds", "15000"], '"subscribed":true') as controlling:
            before = fixture.control({"op": "status"})["counters"]
            assert result(client(second, "gatt-denied", "--address", ADDRESSES[0]))["gatt_denied"]
            denied(client(second, "read", "--address", ADDRESSES[0]))
            unchanged(fixture, before, {"Connect", "Disconnect", "ReadValue", "WriteValue", "StartNotify", "DescriptorReadValue", "DescriptorWriteValue"})
            with job(second, "observer", ["listen-values", "--address", ADDRESSES[0], "--milliseconds", "1500"], '"listening":true') as observing:
                fixture.control({"op": "notify", "device": 1, "value": [0x61, 0x62]})
                wait_for("authorized notification", lambda: '"notification":[97,98]' in controlling()["output"], 5)
                observed = wait_for("unsubscribed peer observation", lambda: (state if (state := observing())["code"] is not None else None), 5)
                assert result(observed)["values"] == [], "GATT notification crossed VM boundary"
        # Stopping the process alone does not transfer its VM-wide control lease.
        before = fixture.control({"op": "status"})["counters"]
        first.grants([(phones[0], "ios-device")])
        unchanged(fixture, before, {"Disconnect"})
        assert fixture.control({"op": "status"})["connected"][0], "revoke disconnected the shared host device"
        fixture.control({"op": "connected", "device": 1, "connected": False})
        wait_for("disconnected host fixture", lambda: not fixture.control({"op": "status"})["connected"][0], 5)
        assert result(client(second, "exercise", "--address", ADDRESSES[0], "--write", "314159"))["written"] == [49, 65, 89]
    finally:
        second.grants([(phones[1], "ios-device"), (temporary, "device")])
        first.grants([(phones[0], "ios-device"), (paired, "device")])


def host_connection(guest):
    fixture = guest.fixture
    fixture.control({"op": "connected", "device": 1, "connected": True})
    try:
        before = fixture.control({"op": "status"})["counters"]
        assert result(client(guest, "gatt-denied", "--address", ADDRESSES[0]))["cached_values_absent"]
        denied(client(guest, "read", "--address", ADDRESSES[0]))
        unchanged(fixture, before, {"Connect", "Disconnect", "ReadValue", "WriteValue", "StartNotify", "DescriptorReadValue", "DescriptorWriteValue"})
        assert fixture.control({"op": "status"})["connected"][0]
    finally:
        fixture.control({"op": "connected", "device": 1, "connected": False})


def stale_connection(guest):
    fixture = guest.fixture
    with job(guest, "stale-owner", ["subscribe", "--address", ADDRESSES[0], "--milliseconds", "15000"], '\"subscribed\":true'):
        fixture.control({"op": "connected", "device": 1, "connected": False})
        def retired():
            snapshot = result(client(guest, "catalog", "--address", ADDRESSES[0]))
            return snapshot if snapshot["connected"] is False and snapshot["notifying"] is False and not snapshot["has_value"] else None
        wait_for("old control lease retired", retired, 10)
        fixture.control({"op": "connected", "device": 1, "connected": True})
        before = fixture.control({"op": "status"})["counters"]
        assert result(client(guest, "gatt-denied", "--address", ADDRESSES[0]))["gatt_denied"]
        denied(client(guest, "read", "--address", ADDRESSES[0]))
        unchanged(fixture, before, {"Connect", "Disconnect", "ReadValue", "WriteValue", "StartNotify", "DescriptorReadValue", "DescriptorWriteValue"})
    fixture.control({"op": "connected", "device": 1, "connected": False})
