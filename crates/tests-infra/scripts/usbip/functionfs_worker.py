"""Fixed vendor control and bulk echo implemented on test-owned FunctionFS endpoints."""
import ctypes
import errno
import json
import os
from pathlib import Path
import signal
import struct
import sys
import threading
import time


MAXIMUM = 4096
RECONNECT = {errno.EAGAIN, errno.EIDRM, errno.ENODEV, errno.EPIPE, errno.ESHUTDOWN, errno.EINTR}


def descriptors():
    interface = bytes([9, 4, 0, 0, 2, 0xff, 0, 0, 1])
    def endpoints(packet):
        return interface + b"".join(struct.pack("<BBBBHB", 7, 5, address, 2, packet, 0)
                                    for address in (1, 0x82))
    payload = endpoints(64) + endpoints(512)
    # V2, full/high speed, and device-recipient vendor controls; three descriptors per speed.
    return struct.pack("<5I", 3, 20 + len(payload), 1 | 2 | 64, 3, 3) + payload


def strings():
    payload = struct.pack("<H", 0x409) + b"Firemage vendor fixture\0"
    return struct.pack("<4I", 2, 16 + len(payload), 1, 1) + payload


def stall(descriptor, incoming):
    try:
        if incoming:
            os.read(descriptor, 1)
        else:
            os.write(descriptor, b"\0")
    except OSError as error:
        if error.errno not in RECONNECT | {errno.EL2HLT}:
            raise


def control(descriptor):
    saved = b""
    while True:
        try:
            events = os.read(descriptor, 12 * 16)
            assert events and len(events) % 12 == 0, "invalid FunctionFS event batch"
            for offset in range(0, len(events), 12):
                event = events[offset:offset + 12]
                if event[8] != 4:
                    continue
                kind, request, value, index, length = struct.unpack("<BBHHH", event[:8])
                if value or index or not 0 < length <= MAXIMUM:
                    stall(descriptor, bool(kind & 0x80))
                elif (kind, request) == (0x40, 0x5b):
                    saved = os.read(descriptor, length)
                    assert len(saved) == length, "short vendor control write"
                elif (kind, request) == (0xc0, 0x5c) and length == len(saved):
                    assert os.write(descriptor, saved) == len(saved), "short vendor control read"
                else:
                    stall(descriptor, bool(kind & 0x80))
        except OSError as error:
            if error.errno not in RECONNECT:
                raise
            time.sleep(0.01)


def bulk(outgoing, incoming):
    try:
        while True:
            try:
                payload = os.read(outgoing, MAXIMUM)
                if payload:
                    assert os.write(incoming, payload) == len(payload), "short vendor bulk echo"
            except OSError as error:
                if error.errno not in RECONNECT:
                    raise
                time.sleep(0.01)
    except BaseException as error:
        print(f"FunctionFS bulk failed: {error}", file=sys.stderr, flush=True)
        os._exit(1)


def main():
    assert len(sys.argv) == 3 and os.geteuid() == 0, "FunctionFS responder is a root test helper"
    path = Path(sys.argv[1]).resolve(strict=True)
    assert path.parent.parent == Path("/var/lib") and path.parent.name.startswith("fm-usb-device-")
    expected = int(sys.argv[2])
    assert expected > 1 and os.getppid() == expected, "FunctionFS owner exited before startup"
    assert ctypes.CDLL(None, use_errno=True).prctl(1, signal.SIGKILL) == 0
    assert os.getppid() == expected, "FunctionFS owner exited during startup"
    endpoint = os.open(path / "ep0", os.O_RDWR | os.O_CLOEXEC)
    for value in (descriptors(), strings()):
        assert os.write(endpoint, value) == len(value), "short FunctionFS registration"
    outgoing = os.open(path / "ep1", os.O_RDWR | os.O_CLOEXEC)
    incoming = os.open(path / "ep2", os.O_RDWR | os.O_CLOEXEC)
    threading.Thread(target=bulk, args=(outgoing, incoming), daemon=True).start()
    print(json.dumps({"ready": True, "pid": os.getpid()}), flush=True)
    control(endpoint)


if __name__ == "__main__":
    main()
