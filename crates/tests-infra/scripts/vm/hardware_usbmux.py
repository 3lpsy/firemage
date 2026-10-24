"""Test-owned usbmuxd with two devices, real Lockdown TLS and opaque streams."""
import collections
import contextlib
import os
import plistlib
import socket
import socketserver
import ssl
import struct
import subprocess
import threading


UDIDS = ("00008030-0000000000000001", "00008030-0000000000000002")


def receive(connection, length):
    result = bytearray()
    while len(result) < length:
        data = connection.recv(length - len(result))
        if not data:
            raise EOFError("device connection closed")
        result.extend(data)
    return bytes(result)


def send_plist(connection, value):
    payload = plistlib.dumps(value)
    connection.sendall(struct.pack(">I", len(payload)) + payload)


def read_plist(connection):
    length, = struct.unpack(">I", receive(connection, 4))
    assert 0 < length <= 1024 * 1024, "invalid Lockdown frame"
    return plistlib.loads(receive(connection, length))


class Fixture(socketserver.ThreadingUnixStreamServer):
    daemon_threads = True
    block_on_close = False

    def __init__(self, directory, gid=None, tunnel=None):
        self.directory, self.tunnel = directory, tunnel
        self.devices = {index + 1: udid for index, udid in enumerate(UDIDS)}
        self.lock = threading.RLock()
        self.listeners, self.connections = {}, set()
        self.counts, self.failures = collections.Counter(), []
        self.path = directory / "usbmuxd.sock"
        self._pairing()
        super().__init__(str(self.path), Handler)
        if gid is not None:
            os.chown(self.path, -1, gid)
        self.path.chmod(0o660)
        self.socket_identity = (self.path.stat().st_dev, self.path.stat().st_ino)
        self.thread = threading.Thread(target=self.serve_forever, daemon=True)
        self.thread.start()

    def _pairing(self):
        cert, key = self.directory / "pair.pem", self.directory / "pair.key"
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
                        "-days", "1", "-subj", "/CN=Hardware test pairing",
                        "-keyout", str(key), "-out", str(cert)],
                       check=True, capture_output=True, timeout=30)
        key.chmod(0o600)
        self.pair = plistlib.dumps({"HostID": "hardware-test-host", "SystemBUID": "hardware-test-buid",
                                   "HostCertificate": cert.read_bytes(), "HostPrivateKey": key.read_bytes(),
                                   "RootCertificate": cert.read_bytes(), "RootPrivateKey": key.read_bytes()})
        self.tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        self.tls.load_cert_chain(cert, key)

    def attached(self, device_id):
        return {"MessageType": "Attached", "DeviceID": device_id,
                "Properties": {"DeviceID": device_id, "ConnectionType": "USB", "ProductID": 4776,
                               "SerialNumber": self.devices[device_id]}}

    def count(self, operation, udid=""):
        with self.lock:
            self.counts[f"{operation}:{udid}"] += 1

    def snapshot(self):
        with self.lock:
            return dict(self.counts)

    def replace(self, device_id, udid=None):
        with self.lock:
            self.devices.pop(device_id, None)
            events = [{"MessageType": "Detached", "DeviceID": device_id}]
            if udid:
                self.devices[device_id] = udid
                events.append(self.attached(device_id))
            for connection in list(self.listeners):
                for event in events:
                    with contextlib.suppress(OSError):
                        reply(connection, 0, event)

    def close(self):
        self.shutdown()
        with self.lock:
            for connection in self.connections:
                with contextlib.suppress(OSError):
                    connection.shutdown(socket.SHUT_RDWR)
        self.server_close()
        self.thread.join(timeout=3)
        with contextlib.suppress(FileNotFoundError):
            current = self.path.stat()
            if (current.st_dev, current.st_ino) == self.socket_identity:
                self.path.unlink()


def reply(connection, tag, value):
    payload = plistlib.dumps(value)
    connection.sendall(struct.pack("<IIII", len(payload) + 16, 1, 8, tag) + payload)


class Handler(socketserver.BaseRequestHandler):
    def handle(self):
        with self.server.lock:
            self.server.connections.add(self.request)
        try:
            self.commands()
        except (EOFError, OSError):
            pass
        except Exception as error:
            with self.server.lock:
                self.server.failures.append(type(error).__name__)
        finally:
            with self.server.lock:
                self.server.listeners.pop(self.request, None)
                self.server.connections.discard(self.request)

    def commands(self):
        connection, fixture = self.request, self.server
        while True:
            length, version, message, tag = struct.unpack("<IIII", receive(connection, 16))
            assert 16 <= length <= 65536 and version == 1 and message == 8
            value = plistlib.loads(receive(connection, length - 16))
            operation = value["MessageType"]
            udid = value.get("PairRecordID", "")
            if operation == "Connect":
                udid = fixture.devices.get(value.get("DeviceID"), "")
            fixture.count(operation, udid)
            if operation == "ListDevices":
                with fixture.lock:
                    reply(connection, tag, {"DeviceList": [fixture.attached(key) for key in fixture.devices]})
            elif operation == "Listen":
                with fixture.lock:
                    reply(connection, tag, {"MessageType": "Result", "Number": 0})
                    fixture.listeners[connection] = tag
                    for key in fixture.devices:
                        reply(connection, 0, fixture.attached(key))
                receive(connection, 1)
                return
            elif operation == "ReadBUID":
                reply(connection, tag, {"BUID": "hardware-test-buid"})
            elif operation == "ReadPairRecord" and udid in fixture.devices.values():
                reply(connection, tag, {"PairRecordData": fixture.pair})
            elif operation == "Connect" and udid:
                port = socket.ntohs(value["PortNumber"])
                fixture.count(f"port-{port}", udid)
                reply(connection, tag, {"MessageType": "Result", "Number": 0})
                if port == 62078:
                    self.lockdown(udid)
                elif port == 62079 and fixture.tunnel:
                    fixture.tunnel.serve(connection, udid)
                else:
                    while data := connection.recv(65536):
                        fixture.count("echo", udid)
                        connection.sendall(data)
                return
            else:
                reply(connection, tag, {"MessageType": "Result", "Number": 2})

    def lockdown(self, udid):
        connection, fixture = self.request, self.server
        try:
            while True:
                value = read_plist(connection)
                operation = value["Request"]
                fixture.count(operation, udid)
                result = {"Request": operation}
                if operation == "StartSession":
                    result.update(SessionID="hardware-test-session", EnableSessionSSL=True)
                    send_plist(connection, result)
                    connection = fixture.tls.wrap_socket(connection, server_side=True)
                    with fixture.lock:
                        fixture.connections.add(connection)
                    continue
                if operation == "GetValue":
                    values = {"ProductVersion": "18.0", "UniqueDeviceID": udid, "DeviceName": "Fixture phone"}
                    result["Value"] = values if not value.get("Key") else values[value["Key"]]
                elif operation == "StartService" and value.get("Service") == "com.apple.internal.devicecompute.CoreDeviceProxy":
                    result.update(Port=62079, EnableServiceSSL=False, Service=value["Service"])
                elif operation != "StopSession":
                    result["Error"] = "UnsupportedRequest"
                send_plist(connection, result)
                if operation == "StopSession":
                    return
        finally:
            with fixture.lock:
                fixture.connections.discard(connection)
            connection.close()
