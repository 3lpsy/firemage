"""Real guest usbmuxd clients, cross-owner denial and CoreDevice data revocation."""
from .harness import wait_for
from .hardware_usbmux import UDIDS


def devices(guest, host=None):
    action = {"kind": "usb", "message": {"MessageType": "ListDevices"}}
    if host:
        action["host"] = host
    result = guest.call(action)
    assert "DeviceList" in result, result
    return result["DeviceList"]


def selected(guest, udid, host=None):
    rows = devices(guest, host)
    assert len(rows) == 1 and rows[0]["Properties"]["SerialNumber"] == udid, rows
    return rows[0]["DeviceID"]


def verify(first, second, phones):
    fixture = first.fixture
    for guest, phone in zip((first, second), phones):
        guest.grants([(phone, "ios-device")])
    ids = [selected(guest, udid) for guest, udid in zip((first, second), UDIDS)]
    assert selected(first, UDIDS[0], first.network["gateway6"]) == ids[0], "dual-stack listeners use different device maps"
    for guest, udid in zip((first, second), UDIDS):
        result = guest.call({"kind": "ios-list"})
        assert udid in result.get("output", "") and next(value for value in UDIDS if value != udid) not in result["output"], result
        result = guest.call({"kind": "usb", "message": {"MessageType": "ReadPairRecord", "PairRecordID": udid}})
        assert result.get("valid_pair") and result["pair_record_bytes"] > 0, result
        notice = guest.call({"kind": "usb", "message": {"MessageType": "Listen"}})
        assert notice["Properties"]["SerialNumber"] == udid
    before = fixture.usb.snapshot()
    for guest, forbidden in ((first, UDIDS[1]), (second, UDIDS[0])):
        for message in ({"MessageType": "ReadPairRecord", "PairRecordID": forbidden},
                        {"MessageType": "SavePairRecord", "PairRecordID": forbidden},
                        {"MessageType": "DeletePairRecord", "PairRecordID": forbidden},
                        {"MessageType": "Connect", "DeviceID": 4294967295, "PortNumber": 12345}):
            result = guest.call({"kind": "usb", "message": message})
            assert result.get("Number", 1) != 0, result
    after = fixture.usb.snapshot()
    ensure_denials_stayed_local(before, after)
    assert first.call({"kind": "stream-open", "name": "opaque", "device": ids[0]})["ok"]
    assert first.call({"kind": "stream-exchange", "name": "opaque"})["bytes"] == 16384
    original_ports = first.status()["endpoints"]
    first.grants([])
    result = first.call({"kind": "stream-exchange", "name": "opaque"})
    assert result.get("ok") is False, "revocation retained an active device stream"
    first.call({"kind": "stream-close", "name": "opaque"})
    before = fixture.usb.snapshot()
    result = first.call({"kind": "stream-open", "name": "stale", "device": ids[0]})
    assert result.get("ok") is False, result
    assert fixture.usb.snapshot().get("Connect:" + UDIDS[0], 0) == before.get("Connect:" + UDIDS[0], 0)
    first.grants([(phones[0], "ios-device")])
    assert first.status()["endpoints"] == original_ports, "last revoke changed reserved client ports"
    renewed = selected(first, UDIDS[0])
    assert renewed > ids[0], "retired USB ID was reused after grant generation changed"
    assert first.call({"kind": "stream-open", "name": "retired", "device": ids[0]}).get("ok") is False
    _coredevice(first, phones[0])


def ensure_denials_stayed_local(before, after):
    for name in before.keys() | after.keys():
        if name.partition(":")[0] in ("ReadPairRecord", "SavePairRecord", "DeletePairRecord", "Connect"):
            assert after.get(name, 0) == before.get(name, 0), f"denied usbmuxd request reached host: {name}"


def _coredevice(guest, phone):
    guest.call({"kind": "tunnel-start", "udid": UDIDS[0]})
    try:
        def opened():
            result = guest.call({"kind": "tunnel-open", "udid": UDIDS[0], "name": "coredevice"})
            return result if result.get("ok") else None
        assert wait_for("real go-ios userspace CoreDevice tunnel", opened, 45)["userspace"]
        assert guest.call({"kind": "stream-exchange", "name": "coredevice"})["bytes"] == 16384
        assert guest.fixture.core.handshakes > 0 and guest.fixture.core.packets_up > 0 and guest.fixture.core.packets_down > 0
        guest.grants([])
        before = guest.fixture.usb.snapshot()
        assert guest.call({"kind": "stream-exchange", "name": "coredevice"}).get("ok") is False
        assert guest.fixture.usb.snapshot().get("Connect:" + UDIDS[0], 0) == before.get("Connect:" + UDIDS[0], 0)
        guest.call({"kind": "stream-close", "name": "coredevice"})
    finally:
        guest.call({"kind": "tunnel-stop"})
        guest.grants([(phone, "ios-device")])
