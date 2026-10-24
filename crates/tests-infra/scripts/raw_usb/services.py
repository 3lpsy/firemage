"""Actual host-device correlation prevents raw/usbmuxd double ownership both ways."""
import contextlib
import json
from pathlib import Path
import tempfile
import uuid

from vm.harness import wait_for
from vm.hardware_usbmux import Fixture as Usbmuxd
from .fixture import Guest


class CorrelatedUsbmuxd(Usbmuxd):
    def __init__(self, directory, gid, devices):
        self.physical = devices
        super().__init__(directory, gid)
        with self.lock:
            self.devices = {index + 1: item.serial for index, item in enumerate(devices)}

    def attached(self, device_id):
        physical = self.physical[device_id - 1]
        return {"MessageType": "Attached", "DeviceID": device_id, "Properties": {
            "DeviceID": device_id, "ConnectionType": "USB", "LocationID": physical.devid,
            "ProductID": int((physical.device / "idProduct").read_text(), 16), "SerialNumber": physical.serial}}


def bindings(guest, devices, allow_error=False):
    current = guest.status()
    old = {item["device"]: item["id"] for item in current["desired"]["grants"]}
    grants = [{"id": old.get(device["id"], str(uuid.uuid4())), "device": device["id"], "access": access}
              for device, access in devices]
    result = guest.harness.request("PUT", f"/v1/vms/{guest.vm}/hardware", {
        "revision": current["revision"], "desired": {"grants": grants, "recording": True}})
    assert allow_error or not result["error"], result
    guest.call({"op": "service", "action": {"kind": "configure", "endpoints": result["endpoints"]}})
    return result


def exchange(guest, name):
    return guest.call({"op": "service", "action": {"kind": "stream-exchange", "name": name}})


def verify(fixture):
    harness = fixture.harness
    first, second = fixture.gadget(uuid.uuid4().hex), fixture.gadget(uuid.uuid4().hex)
    raw = [fixture.enroll(first, "mixed-raw-first"), fixture.enroll(second, "mixed-raw-second")]
    initial = harness.env["FIREMAGE_HARDWARE"]
    guest = None
    with tempfile.TemporaryDirectory(prefix="fm-raw-mux-", dir="/var/lib") as temporary:
        directory = Path(temporary)
        directory.chmod(0o755)
        mux = CorrelatedUsbmuxd(directory, harness.uid_base, [first, second])
        primary = None
        try:
            harness.stop_server()
            config = json.loads(initial)
            config["usbmuxd"] = {"socket": str(mux.path), "peer_uid": 0}
            harness.env["FIREMAGE_HARDWARE"] = json.dumps(config)
            harness.start_server()
            catalog = []
            for index, physical in enumerate((first, second)):
                observation = wait_for("correlated usbmuxd observation", lambda: next((item for item in fixture.inventory()["observations"]
                    if item["identity"].get("udid") == physical.serial), None))
                catalog.append(fixture.enroll_observation(observation, f"mixed-service-{index}"))
            name = "raw-service-conflict"
            network = harness.request("POST", "/v1/networks", {"name": name, "subnet": "198.19.117.0/24",
                "gateway": "198.19.117.1", "policy": {"mode": "isolated"}})
            harness.networks.append(network["name"])
            attachment = harness.request("GET", f"/v1/networks/{name}/suggestion")
            guest = Guest(fixture, name, network=attachment)
            status = bindings(guest, [(catalog[0], "usbmuxd"), (catalog[1], "usbmuxd")])
            assert status["endpoints"]["usbmuxd"]
            listing = guest.call({"op": "service", "action": {"kind": "usb", "message": {"MessageType": "ListDevices"}}})
            identifiers = {item["Properties"]["SerialNumber"]: item["DeviceID"] for item in listing["DeviceList"]}
            for physical in (first, second):
                guest.call({"op": "service", "action": {"kind": "stream-open", "name": physical.serial,
                    "device": identifiers[physical.serial]}})
            failed = bindings(guest, [(catalog[0], "usbmuxd"), (catalog[1], "usbmuxd"), (raw[0], "raw-usb")], True)
            assert failed["pending"] and failed["error"], failed
            assert exchange(guest, first.serial)["bytes"] == exchange(guest, second.serial)["bytes"] == 16384
            # Replacing one service grant retires only that physical claim before raw takeover.
            first.stop_echo()
            changed = bindings(guest, [(catalog[1], "usbmuxd"), (raw[0], "raw-usb")])
            assert changed["endpoints"]["usbmuxd"] == status["endpoints"]["usbmuxd"]
            revoked = guest.call({"op": "service", "action": {"kind": "stream-exchange", "name": first.serial}}, allow_error=True)
            assert "error" in revoked, revoked
            for physical in (first, second):
                guest.call({"op": "service", "action": {"kind": "stream-close", "name": physical.serial}})
            listing = guest.call({"op": "service", "action": {"kind": "usb", "message": {"MessageType": "ListDevices"}}})
            assert len(listing["DeviceList"]) == 1, listing
            remaining = listing["DeviceList"][0]
            assert remaining["Properties"]["SerialNumber"] == second.serial, remaining
            guest.call({"op": "service", "action": {"kind": "stream-open", "name": second.serial,
                "device": remaining["DeviceID"]}})
            assert exchange(guest, second.serial)["bytes"] == 16384
            guest.open(first, "mixed-raw")
            failed = bindings(guest, [(catalog[0], "usbmuxd"), (raw[0], "raw-usb")], True)
            assert failed["pending"] and failed["error"], failed
            guest.exchange("mixed-raw")
            bindings(guest, [(raw[0], "raw-usb"), (catalog[1], "usbmuxd")])
            guest.exchange("mixed-raw")
            first.stop_echo()
            bindings(guest, [])
            assert first.host_exchange() == second.host_exchange() == 2816
            fixture.report["raw_usbmuxd_bidirectional_conflicts"] = True
            fixture.report["unrelated_raw_preserved_by_service_edit"] = True
        except BaseException as error:
            primary = error
            raise
        finally:
            errors = []
            if guest is not None:
                try:
                    guest.close()
                    fixture.guests.remove(guest)
                except Exception as error:
                    errors.append(f"mixed guest cleanup: {error}")
            for label, operation in (("daemon stop", harness.stop_server),
                                     ("configuration restore", lambda: harness.env.update(FIREMAGE_HARDWARE=initial)),
                                     ("usbmuxd close", mux.close), ("daemon restore", harness.start_server)):
                try:
                    operation()
                except Exception as error:
                    errors.append(f"{label}: {error}")
            fixture.report["service_cleanup_errors"] = errors
            if errors:
                if primary is None:
                    raise AssertionError(errors)
                primary.add_note(f"mixed service cleanup failed: {errors}")
    print("PASS raw USB/usbmuxd: verified physical conflicts in both directions, raw streams retained across service edits", flush=True)
