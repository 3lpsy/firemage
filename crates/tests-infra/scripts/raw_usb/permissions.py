"""Actual unprivileged identities open nodes; the root probe never substitutes an open FD."""
import errno
import json
import os
from pathlib import Path
import select
import signal
import socket
import termios
import time
import tty

import raw_classes
import raw_iso

STREAMS = {}


def devices():
    result = []
    for device in Path("/sys/bus/usb/devices").iterdir():
        try:
            if not (device / "serial").is_file() or "vhci_hcd." not in str(device.resolve()):
                continue
            bus, number = int((device / "busnum").read_text()), int((device / "devnum").read_text())
            nodes = []
            for pattern in ("*/tty/ttyACM*", "*/*/hidraw/hidraw*", "*/host*/target*/*/block/*/*/partition"):
                for node in device.glob(pattern):
                    node = node.parent if node.name == "partition" else node
                    nodes.append(str(Path("/dev") / node.name))
            raw = f"/dev/bus/usb/{bus:03}/{number:03}"
            result.append({"serial": (device / "serial").read_text().strip(), "raw": raw, "nodes": nodes,
                           "device": str(device.resolve())})
        except FileNotFoundError:
            continue
    return result


def selected(serial):
    matches = [item for item in devices() if item["serial"] == serial]
    assert len(matches) == 1, matches
    return matches[0]


def exchange(descriptor):
    payload, received, sent = bytes(range(256)) * 64, bytearray(), 0
    deadline = time.monotonic() + 8
    while len(received) < len(payload) and time.monotonic() < deadline:
        readable, writable, _ = select.select([descriptor], [descriptor] if sent < len(payload) else [], [], 0.1)
        if writable:
            sent += os.write(descriptor, payload[sent:])
        if readable:
            data = os.read(descriptor, 65536)
            if not data:
                raise EOFError("USB serial device disconnected")
            received.extend(data)
    assert received == payload, (sent, len(received))
    return {"bytes": len(received), "uid": os.geteuid(), "gid": os.getegid()}


def _probe(request):
    if request["op"] == "iso-access":
        try:
            descriptor = os.open(raw_iso.device(), os.O_RDWR | os.O_NONBLOCK)
        except PermissionError:
            return {"denied": True, "uid": os.geteuid()}
        os.close(descriptor)
        return {"opened": True, "uid": os.geteuid()}
    if request["op"] == "iso-exchange":
        assert os.geteuid() == 2000
        return {**raw_iso.verify(), "uid": os.geteuid()}
    if request["op"] == "class":
        device = selected(request["serial"])
        return raw_classes.vendor(device) if request["kind"] == "vendor" else raw_classes.probe(request, device)
    if request["op"] == "access":
        device = selected(request["serial"])
        opened, denied = [], []
        for path in [device["raw"], *device["nodes"]]:
            try:
                fd = os.open(path, os.O_RDWR | os.O_NONBLOCK | os.O_NOCTTY)
            except PermissionError:
                denied.append(path)
            else:
                os.close(fd)
                opened.append(path)
        expected = "opened" if os.geteuid() == 2000 else "denied"
        assert len(opened if expected == "opened" else denied) == 1 + len(device["nodes"]), (opened, denied)
        return {expected: len(opened if expected == "opened" else denied), "uid": os.geteuid()}
    if request["op"] == "protected":
        for path, flags in (("/firemage/input/firemage/control.json", os.O_RDONLY),
                            ("/run/firemage-control/ready", os.O_RDONLY),
                            ("/sys/devices/platform/vhci_hcd.0/attach", os.O_WRONLY),
                            ("/sys/devices/platform/vhci_hcd.0/detach", os.O_WRONLY)):
            try:
                fd = os.open(path, flags)
            except PermissionError:
                continue
            os.close(fd)
            raise AssertionError(f"unprivileged process opened {path}")
        with socket.socket(socket.AF_VSOCK, socket.SOCK_STREAM) as listener:
            try:
                listener.bind((socket.VMADDR_CID_ANY, 1020))
            except PermissionError:
                pass
            else:
                raise AssertionError("unprivileged process bound host USB handoff port")
        return {"protected": True, "uid": os.geteuid()}
    raise AssertionError("unknown permission probe")


def _line(channel):
    value = bytearray()
    while len(value) <= 65536:
        byte = channel.recv(1)
        if not byte:
            raise EOFError("unprivileged probe closed")
        if byte == b"\n":
            return json.loads(value)
        value.extend(byte)
    raise AssertionError("oversized unprivileged probe response")


def _child(channel, uid):
    os.setgroups([])
    os.setgid(uid)
    os.setuid(uid)
    descriptor = None
    while True:
        request = _line(channel)
        try:
            if request["op"] in ("open", "hid-open"):
                device = selected(request["serial"])
                assert len(device["nodes"]) == 1, device
                descriptor = os.open(device["nodes"][0], os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
                if request["op"] == "open":
                    tty.setraw(descriptor, when=termios.TCSANOW)
                result = {"opened": True, "uid": os.geteuid()}
            elif request["op"] == "hid-exchange":
                result = raw_classes.hid(descriptor, bytes.fromhex(request["payload"]))
            elif request["op"] == "exchange":
                result = exchange(descriptor)
            else:
                result = _probe(request)
        except BaseException as error:
            result = {"error": f"{type(error).__name__}: {error}", "errno": getattr(error, "errno", None)}
        channel.sendall(json.dumps(result).encode() + b"\n")


def start(name, uid=2000):
    assert name not in STREAMS and len(STREAMS) < 8
    parent, child = socket.socketpair()
    pid = os.fork()
    if pid == 0:
        parent.close()
        try:
            _child(child, uid)
        finally:
            os._exit(0)
    child.close()
    parent.settimeout(12)
    STREAMS[name] = (pid, parent)


def call(name, request):
    channel = STREAMS[name][1]
    channel.sendall(json.dumps(request).encode() + b"\n")
    return _line(channel)


def close(name):
    pid, channel = STREAMS.pop(name)
    channel.close()
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    os.waitpid(pid, 0)


def once(request, uid):
    name = "permission"
    start(name, uid)
    try:
        result = call(name, request)
        assert "error" not in result, result
        return result
    finally:
        close(name)
