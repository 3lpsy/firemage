"""Guest serial/status probe; production firemage-guest owns every VHCI attachment."""
import json
import os
from pathlib import Path
import select
import socket
import time
import tty

import guest_security
import iso_guest
import usbfs_guest

VHCI = Path("/sys/devices/platform/vhci_hcd.0")


def line(connection):
    result = bytearray()
    while len(result) < 65536:
        value = connection.recv(1)
        if not value:
            raise EOFError("host disconnected")
        if value == b"\n":
            return json.loads(result)
        result.extend(value)
    raise ValueError("oversized proof request")


def listener(port):
    result = socket.socket(socket.AF_VSOCK, socket.SOCK_STREAM)
    result.bind((socket.VMADDR_CID_ANY, port))
    result.listen(2)
    return result


def exchange():
    paths = list(Path("/dev").glob("ttyACM*"))
    assert len(paths) == 1, paths
    descriptor = os.open(paths[0], os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
    try:
        tty.setraw(descriptor)
        payload = bytes(range(256)) * 64
        received = bytearray()
        sent = 0
        deadline = time.monotonic() + 10
        while len(received) < len(payload) and time.monotonic() < deadline:
            readable, writable, _ = select.select([descriptor], [descriptor] if sent < len(payload) else [], [], 0.1)
            if writable:
                sent += os.write(descriptor, payload[sent:])
            if readable:
                received.extend(os.read(descriptor, 65536))
        assert received == payload, (sent, len(received))
        return {"bytes": len(received), "node": str(paths[0])}
    finally:
        os.close(descriptor)


def main():
    assert os.geteuid() == 0
    assert (VHCI / "attach").exists(), "hardware guest kernel lacks VHCI"
    assert Path("/run/firemage-control/ready").is_file(), "production guest helper is not ready"
    with listener(53) as server:
        print("USBIP_GUEST_READY", flush=True)
        while True:
            connection, peer = server.accept()
            with connection:
                try:
                    assert peer[0] == 2, "control peer must be the host CID"
                    connection.settimeout(15)
                    request = line(connection)
                    if request == {"op": "status"}:
                        result = {"nodes": [str(p) for p in Path("/dev").glob("ttyACM*")],
                                  "vhci": (VHCI / "status").read_text(), "errors": []}
                    elif request == {"op": "usbfs-configure"}:
                        result = usbfs_guest.mutate()
                    elif request == {"op": "usbfs-reset"}:
                        result = usbfs_guest.mutate(reset=True)
                    elif request == {"op": "exchange"}:
                        result = exchange()
                    elif request == {"op": "nonroot"}:
                        result = guest_security.verify()
                    elif request == {"op": "iso-status"}:
                        result = {"present": iso_guest.is_present()}
                    elif request == {"op": "iso-exchange"}:
                        result = iso_guest.verify()
                    else:
                        raise ValueError("unknown proof command")
                except Exception as error:
                    result = {"error": f"{type(error).__name__}: {error}"}
                connection.sendall(json.dumps(result).encode() + b"\n")


if __name__ == "__main__":
    main()
