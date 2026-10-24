"""Protocol and real-VM acceptance for optional host Hardware forwarding."""
import json
import secrets
import sys

from .harness import wait_for
from .hardware_fixture import Fixture
from .hardware_identity import verify as socket_identity
from .hardware_vm import Guest
from .hardware_usbmux import UDIDS
from .hardware_usb_cases import verify as usb, selected
from .hardware_usb_epochs import verify as usb_epochs
from .hardware_bluetooth_cases import verify as bluetooth
from .hardware_lifecycle import verify as lifecycle
from . import hardware_environment
from .ipv6_management import response


def verify(harness):
    member, password = None, None
    report = {"physical_devices": "unverified"}
    socket_identity(harness)
    with Fixture(harness) as fixture:
        guests = fixture.guests
        try:
            phones = [fixture.enroll(lambda value, udid=udid: value.get("udid") == udid, f"phone-{index}")
                      for index, udid in enumerate(UDIDS)]
            password = secrets.token_urlsafe(32)
            member = harness.request("POST", "/v1/users", {"username": "hardware-member", "password": password, "admin": True})
            token = harness.request("POST", "/v1/auth/login", {"username": "hardware-member", "password": password})["token"]
            for name, index, families, owner in (("hardware-dual", 110, "dual", harness.token),
                                                 ("hardware-v6", 111, "ipv6", token)):
                Guest(fixture, name, index, families, owner)
            harness.request("PUT", f"/v1/users/{member['id']}", {
                "username": "hardware-member", "admin": False, "disabled": False})
            first, second = guests
            status, _, body = response(harness, "/v1/me", token=token)
            assert status == 401, (status, body)
            token = harness.request("POST", "/v1/auth/login", {"username": "hardware-member", "password": password})["token"]
            second.token = token
            usb(first, second, phones)
            usb_epochs(first, second)
            _authorization(harness, first, second, phones, token)
            sensor = bluetooth(first, second, phones)
            lifecycle(first, phones[0], sensor, second)
            # IPv4-only grants use the same protocol and isolated gateway admission. The grant
            # follows boot, so only the live overlay can give new sessions the client variable.
            third = Guest(fixture, "hardware-v4", 112, "ipv4", harness.token, web_terminal={})
            third.grants([(phones[1], "ios-device")])
            hardware_environment.verify(third, granted=True)
            device = selected(third, UDIDS[1])
            assert third.call({"kind": "stream-open", "name": "v4", "device": device})["ok"]
            assert third.call({"kind": "stream-exchange", "name": "v4"})["ok"]
            third.call({"kind": "stream-close", "name": "v4"})
            third.grants([])
            hardware_environment.verify(third, granted=False)
            assert first.call({"kind": "tcp-denied", "host": second.attachment["address6"], "port": 10080})["denied"]
            for guest in guests:
                assert guest.call({"kind": "tcp-denied", "host": "gateway.firemage.internal", "port": fixture.denied_port})["denied"]
                rows = wait_for("Hardware traffic metadata", lambda: harness.request(
                    "GET", f"/v1/vms/{guest.vm}/hardware/events?limit=50")["events"], 15)
                text = json.dumps(rows)
                assert all(value not in text for value in ("PRIVATE KEY", "CERTIFICATE", "PairRecordData")), "Hardware recording leaked credentials"
            assert not fixture.usb.failures, fixture.usb.failures
            report.update(usb=True, coredevice=True, bluetooth=True, isolation=True, lifecycle=True,
                          families=["ipv4", "ipv6", "dual"], clients=fixture.manifest["files"])
        finally:
            primary = sys.exception()
            cleanup_errors = _cleanup(harness, guests, member, password)
            report["cleanup_errors"] = cleanup_errors
            (harness.results / "hardware-acceptance.json").write_text(json.dumps(report, indent=2))
            if cleanup_errors:
                if primary is not None:
                    primary.add_note(f"Hardware cleanup failed: {cleanup_errors}")
                else:
                    raise AssertionError(f"Hardware cleanup failed: {cleanup_errors}")
    print("PASS Hardware: real guests, device-scoped usbmuxd/CoreDevice/BLE, live revoke and stable lifecycle ports", flush=True)


def _authorization(harness, first, second, phones, token):
    status, _, body = response(harness, f"/v1/vms/{first.vm}/hardware", token=token)
    assert status == 404, (status, body)
    status, _, body = response(harness, "/v1/hardware", token=token)
    assert status == 200, (status, body)
    inventory = json.loads(body)
    assert not inventory["observations"] and {item["id"] for item in inventory["devices"]} == {phones[1]["id"]}
    current = second.status()
    elevated = {"revision": current["revision"], "desired": {"grants": [
        {**current["desired"]["grants"][0], "device": phones[0]["id"]}], "recording": True}}
    status, _, body = response(harness, f"/v1/vms/{second.vm}/hardware", token=token, method="PUT", body=elevated)
    assert status in (400, 403), (status, body)
    assert second.status()["desired"] == current["desired"]


def _cleanup(harness, guests, member, password):
    errors = []
    if member:
        try:
            # Service-map mutations require their owner's administrator identity.
            harness.request("PUT", f"/v1/users/{member['id']}", {
                "username": "hardware-member", "admin": True, "disabled": False})
            token = harness.request("POST", "/v1/auth/login", {
                "username": "hardware-member", "password": password})["token"]
            for guest in guests:
                if guest.token != harness.token:
                    guest.token = token
        except Exception as error:
            errors.append(f"restore cleanup identity: {error}")
    for guest in reversed(guests):
        try:
            errors.extend(guest.close())
        except Exception as error:
            errors.append(f"{guest.name} cleanup: {error}")
    if member:
        try:
            harness.request("DELETE", f"/v1/users/{member['id']}")
        except Exception as error:
            errors.append(f"member delete: {error}")
    return errors
