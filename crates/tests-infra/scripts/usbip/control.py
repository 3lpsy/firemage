"""Production guest-control and single-use USB handoff acceptance."""
import json
import secrets
import struct
import uuid

from .common import connect


def send(connection, value):
    payload = json.dumps(value, separators=(",", ":")).encode()
    assert len(payload) <= 256 * 1024, "oversized guest-control request"
    connection.sendall(struct.pack(">I", len(payload)) + payload)


def receive(connection):
    def exact(count):
        result = bytearray()
        while len(result) < count:
            part = connection.recv(count - len(result))
            if not part:
                raise EOFError("guest-control connection closed")
            result.extend(part)
        return bytes(result)
    length = struct.unpack(">I", exact(4))[0]
    assert 0 < length <= 256 * 1024, "oversized guest-control response"
    return json.loads(exact(length))


def control(path, command, generation=0, denied=False):
    identifier = uuid.uuid4().hex
    with connect(path, 1023) as connection:
        send(connection, {"version": 1, "request_id": identifier, "expected_generation": generation,
                          "generation": generation, "command": command})
        result = receive(connection)
    assert result["version"] == 1 and result["request_id"] == identifier, "guest-control identity mismatch"
    assert result["status"]["generation"] == 0, "USB changed the general control generation"
    if denied:
        assert result["error"], "invalid guest-control request was accepted"
    else:
        assert result["error"] is None, result["error"]
    return result.get("usb")


def prepare(path, devid, speed):
    attachment, token = str(uuid.uuid4()), secrets.token_hex(32)
    result = control(path, {"command": "usb_prepare", "attachment": attachment, "generation": 1,
                           "devid": devid, "speed": {1: "low", 2: "full", 3: "high", 5: "super", 6: "super-plus"}[speed],
                           "token": token})
    assert any(item["attachment"] == attachment and item["state"] == "prepared"
               for item in result["attachments"]), "guest did not reserve the USB attachment"
    return {"version": 1, "attachment": attachment, "generation": 1, "token": token}


def denied_data(path, hello):
    with connect(path, 1020) as connection:
        send(connection, hello)
        try:
            receive(connection)
        except (EOFError, ConnectionResetError):
            return
    raise AssertionError("invalid USB handoff was accepted")


def handoff(path, hello):
    connection = connect(path, 1020)
    try:
        send(connection, hello)
        assert receive(connection) == {"version": 1}, "invalid USB handoff acknowledgement"
        connection.settimeout(None)
        return connection
    except BaseException:
        connection.close()
        raise


def detach(path, hello):
    result = control(path, {"command": "usb_detach", "attachment": hello["attachment"],
                           "generation": hello["generation"]})
    assert all(item["attachment"] != hello["attachment"] for item in result["attachments"]), "USB detach retained its reservation"


def security(path, devid, speed):
    status = control(path, {"command": "usb_capabilities"})
    assert status["available"] and status["max_devices"] > 0 and not status["attachments"], status
    control(path, {"command": "usb_status"}, generation=1, denied=True)
    hello = prepare(path, devid, speed)
    wrong = dict(hello, token=("1" if hello["token"][0] != "1" else "2") + hello["token"][1:])
    denied_data(path, wrong)
    denied_data(path, dict(hello, generation=2))
    detach(path, hello)
    denied_data(path, hello)


def attached(path, hello):
    status = control(path, {"command": "usb_status"})
    assert any(item["attachment"] == hello["attachment"] and item["generation"] == 1
               and item["state"] == "attached" for item in status["attachments"]), status
    denied_data(path, hello)
