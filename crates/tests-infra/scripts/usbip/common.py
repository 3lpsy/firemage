"""Bounded I/O helpers shared by the disposable USB/IP socket proof."""
import json
import socket
import time


def wait_for(name, probe, seconds=15):
    deadline = time.monotonic() + seconds
    last = None
    while time.monotonic() < deadline:
        try:
            value = probe()
            if value:
                return value
        except (FileNotFoundError, ConnectionRefusedError) as error:
            last = error
        time.sleep(0.05)
    raise AssertionError(f"timed out waiting for {name}: {last}")


def line(connection):
    value = bytearray()
    while len(value) <= 65536:
        part = connection.recv(1)
        if not part:
            raise EOFError("USB/IP proof connection closed")
        if part == b"\n":
            return bytes(value)
        value.extend(part)
    raise AssertionError("USB/IP proof response exceeds limit")


def connect(path, port, *, timeout=15):
    connection = socket.socket(socket.AF_UNIX)
    try:
        connection.settimeout(timeout)
        connection.connect(str(path))
        connection.sendall(f"CONNECT {port}\n".encode())
        assert line(connection).startswith(b"OK "), "Firecracker rejected host-originated vsock"
        return connection
    except BaseException:
        connection.close()
        raise


def request(path, value):
    with connect(path, 53) as connection:
        connection.sendall(json.dumps(value).encode() + b"\n")
        result = json.loads(line(connection))
        assert "error" not in result, result
        return result
