"""A replaced BlueZ owner cannot complete an old guest request."""
import concurrent.futures

from .harness import wait_for
from .hardware_bluetooth_security import client, denied, result
from .hardware_fixture import ADDRESSES


def verify(guest):
    fixture = guest.fixture
    fixture.control({"op": "connected", "device": 1, "connected": False})
    wait_for("fixture link disconnected before epoch test", lambda: result(client(guest, "catalog", "--address", ADDRESSES[0]))["connected"] is False, 10)
    original = fixture.control({"op": "status"})
    completed = original["counters"].get("1.ReadCompleted", 0)
    started = original["counters"].get("1.ReadValue", 0)
    ports = guest.status()["endpoints"]
    fixture.control({"op": "delay", "device": 1, "milliseconds": 5000})
    try:
        with concurrent.futures.ThreadPoolExecutor(max_workers=1) as executor:
            pending = executor.submit(client, guest, "read", "--address", ADDRESSES[0])
            wait_for("old-owner pending Bluetooth read", lambda: fixture.control({"op": "status"})["counters"].get("1.ReadValue", 0) > started, 15)
            replaced = fixture.control({"op": "replace-owner"})
            assert replaced["owner"] != original["owner"] and replaced["epoch"] > original["epoch"]
            denied(pending.result(timeout=35))
            wait_for("retired BlueZ owner attempted its late reply", lambda: fixture.control({"op": "status"})["counters"].get("1.ReadCompleted", 0) > completed, 10)
    finally:
        fixture.control({"op": "delay", "device": 1, "milliseconds": 0})
    def recovered():
        result = client(guest, "scan", "--expect", ADDRESSES[0])
        return result if result["code"] == 0 else None
    wait_for("current BlueZ owner recovery", recovered, 30)
    assert guest.status()["endpoints"] == ports, "owner replacement changed guest settings"
