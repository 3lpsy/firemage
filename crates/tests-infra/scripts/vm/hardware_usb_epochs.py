"""Old guest USB IDs must not reach a replacement device or daemon socket."""
import os

from .harness import wait_for
from .hardware_usbmux import Fixture, UDIDS
from .hardware_usb_cases import selected

OTHER = "00008030-0000000000000003"


def verify(first, second):
    fixture = first.fixture
    original = selected(first, UDIDS[0])
    _open(first, "before-device-reuse", original)
    fixture.usb.replace(1, OTHER)
    wait_for("removed USB authority", lambda: not devices_or_empty(first), 20)
    _dead(first, "before-device-reuse")
    before = fixture.usb.snapshot()
    _denied(first, original)
    assert fixture.usb.snapshot().get("Connect:" + OTHER, 0) == before.get("Connect:" + OTHER, 0)
    wait_for("second VM current USB authority", lambda: current(second, UDIDS[1]), 20)
    fixture.usb.replace(1, UDIDS[0])
    renewed = wait_for("renewed USB observation", lambda: current(first, UDIDS[0]), 20)
    assert renewed > original, "reused host numeric ID revived an old guest ID"
    _denied(first, original)
    _open(first, "before-socket-replace", renewed)
    old = fixture.usb
    retired = old.path.with_name("retired-usbmuxd.sock")
    os.rename(old.path, retired)
    try:
        replacement = Fixture(old.directory, first.harness.uid_base, fixture.core)
        fixture.usb = replacement
        # Keep the old daemon and streams alive while replacing its socket inode.
        replacement.replace(1, OTHER)
        wait_for("USB socket replacement epoch", lambda: not devices_or_empty(first), 20)
        _dead(first, "before-socket-replace")
        before = replacement.snapshot()
        _denied(first, renewed)
        assert replacement.snapshot().get("Connect:" + OTHER, 0) == before.get("Connect:" + OTHER, 0)
        replacement.replace(1, UDIDS[0])
        final = wait_for("USB daemon re-observation", lambda: current(first, UDIDS[0]), 20)
        assert final > renewed, "socket replacement reused a guest device ID"
        _denied(first, renewed)
        _open(first, "new-socket", final)
        first.call({"kind": "stream-close", "name": "new-socket"})
        wait_for("second VM USB daemon re-observation", lambda: current(second, UDIDS[1]), 20)
        assert not old.failures, old.failures
    finally:
        old.close()
        retired.unlink(missing_ok=True)


def devices_or_empty(guest):
    result = guest.call({"kind": "usb", "message": {"MessageType": "ListDevices"}})
    return result.get("DeviceList", [])


def current(guest, udid):
    rows = devices_or_empty(guest)
    if len(rows) == 1 and rows[0]["Properties"]["SerialNumber"] == udid:
        return rows[0]["DeviceID"]
    return None


def _open(guest, name, device):
    assert guest.call({"kind": "stream-open", "name": name, "device": device})["ok"]
    assert guest.call({"kind": "stream-exchange", "name": name})["ok"]


def _dead(guest, name):
    assert guest.call({"kind": "stream-exchange", "name": name}).get("ok") is False
    guest.call({"kind": "stream-close", "name": name})


def _denied(guest, device):
    assert guest.call({"kind": "stream-open", "name": "old-epoch", "device": device}).get("ok") is False
