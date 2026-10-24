"""Guest-side real-client and binary stream probes for emulated Hardware acceptance."""
import base64
import http.server
import json
import os
import plistlib
import socket
import struct
import subprocess
import threading
import tempfile
import urllib.request

TOKEN = os.urandom(12).hex()
SETTINGS, STREAMS, JOBS, BLE_JOBS = {}, {}, {}, {}
LOCK = threading.Lock()
BLE_CLIENT = "/opt/hardware/firemage-test-ble"


def receive(connection, length):
    result = bytearray()
    while len(result) < length:
        data = connection.recv(length - len(result))
        if not data:
            raise EOFError("stream closed")
        result.extend(data)
    return bytes(result)


def mux_request(connection, message):
    payload = plistlib.dumps(message)
    connection.sendall(struct.pack("<IIII", len(payload) + 16, 1, 8, 1) + payload)
    return mux_response(connection)


def mux_response(connection, expected_tag=1):
    length, version, message, tag = struct.unpack("<IIII", receive(connection, 16))
    assert 16 <= length <= 1024 * 1024 and version == 1 and message == 8 and tag == expected_tag
    return plistlib.loads(receive(connection, length - 16))


def endpoint(action):
    return action.get("host", "gateway.firemage.internal"), SETTINGS["usbmuxd"]


def environment():
    values = dict(os.environ)
    if SETTINGS.get("usbmuxd"):
        values["USBMUXD_SOCKET_ADDRESS"] = f"tcp://gateway.firemage.internal:{SETTINGS['usbmuxd']}"
    if SETTINGS.get("bluetooth"):
        values["DBUS_SYSTEM_BUS_ADDRESS"] = f"tcp:host=gateway.firemage.internal,port={SETTINGS['bluetooth']}"
    return values


def probe(action):
    kind = action["kind"]
    if kind == "identity":
        return {"token": TOKEN}
    if kind == "configure":
        SETTINGS.update(action["endpoints"])
        return {"ok": True}
    if kind == "usb":
        with socket.create_connection(endpoint(action), timeout=3) as connection:
            result = mux_request(connection, action["message"])
            if action["message"]["MessageType"] == "Listen" and result.get("Number") == 0:
                result = mux_response(connection, expected_tag=0)
            if "PairRecordData" in result:
                pair = result.pop("PairRecordData")
                result["pair_record_bytes"] = len(pair)
                result["valid_pair"] = "HostCertificate" in plistlib.loads(pair)
            return result
    if kind == "tcp-open":
        STREAMS[action["name"]] = socket.create_connection((action["host"], action["port"]), timeout=3)
        return {"ok": True}
    if kind == "stream-open":
        connection = socket.create_connection(endpoint(action), timeout=3)
        try:
            result = mux_request(connection, {"MessageType": "Connect", "DeviceID": action["device"],
                                               "PortNumber": socket.htons(action.get("port", 12345))})
            assert result.get("Number") == 0, result
            STREAMS[action["name"]] = connection
            return {"ok": True}
        except BaseException:
            connection.close()
            raise
    if kind == "stream-exchange":
        connection = STREAMS[action["name"]]
        payload = bytes(range(256)) * 64
        connection.sendall(payload)
        assert receive(connection, len(payload)) == payload
        return {"ok": True, "bytes": len(payload)}
    if kind == "stream-close":
        STREAMS.pop(action["name"]).close()
        return {"ok": True}
    if kind == "ios-list":
        result = subprocess.run(["/opt/hardware/ios", "list"], env=environment(), capture_output=True, timeout=20)
        assert result.returncode == 0, result.stderr.decode()[-1024:]
        return {"output": result.stdout.decode()}
    if kind == "tunnel-start":
        output = open("/firemage/output/hardware-tunnel.log", "ab", buffering=0)
        process = subprocess.Popen(["/opt/hardware/ios", "tunnel", "start", "--userspace",
                                    "--tunnel-info-port=60205", "--udid=" + action["udid"]],
                                   env=environment(), stdout=output, stderr=output)
        output.close()
        JOBS["tunnel"] = process
        return {"pid": process.pid}
    if kind == "tunnel-open":
        with urllib.request.urlopen("http://127.0.0.1:60205/tunnel/" + action["udid"], timeout=3) as response:
            tunnel = json.load(response)
        connection = socket.create_connection(("127.0.0.1", tunnel["userspaceTunPort"]), timeout=5)
        connection.sendall(socket.inet_pton(socket.AF_INET6, tunnel["address"]) + struct.pack("<I", tunnel["rsdPort"]))
        STREAMS[action["name"]] = connection
        return {"ok": True, "userspace": tunnel["userspaceTun"]}
    if kind == "tunnel-stop":
        process = JOBS.pop("tunnel")
        process.terminate()
        process.wait(timeout=10)
        return {"ok": True}
    if kind in ("ble", "ble-start"):
        assert action["arguments"][0] in ("scan", "exercise", "read", "subscribe", "catalog", "forbidden", "gatt-denied", "listen-values")
        assert len(action["arguments"]) <= 16 and all(isinstance(value, str) and len(value) <= 1024 for value in action["arguments"])
        if kind == "ble-start":
            name = action["name"]
            assert name not in BLE_JOBS and len(BLE_JOBS) < 4
            output = tempfile.TemporaryFile()
            process = subprocess.Popen([BLE_CLIENT, *action["arguments"]],
                                       env=environment(), stdout=output, stderr=output)
            BLE_JOBS[name] = (process, output)
            return {"started": True}
        result = subprocess.run([BLE_CLIENT, *action["arguments"]],
                                env=environment(), capture_output=True, timeout=35)
        return {"code": result.returncode, "output": result.stdout.decode()[-8192:],
                "error": result.stderr.decode()[-2048:]}
    if kind in ("ble-status", "ble-stop"):
        process, output = BLE_JOBS[action["name"]]
        if kind == "ble-stop" and process.poll() is None:
            process.terminate()
            process.wait(timeout=5)
        length = os.fstat(output.fileno()).st_size
        result = {"code": process.poll(), "output": os.pread(output.fileno(), 16384, max(0, length - 16384)).decode()}
        if kind == "ble-stop":
            BLE_JOBS.pop(action["name"])
            output.close()
        return result
    if kind == "tcp-denied":
        try:
            connection = socket.create_connection((action["host"], action["port"]), timeout=2)
            connection.close()
            return {"denied": False}
        except OSError:
            return {"denied": True}
    if kind == "dbus-auth":
        with socket.create_connection(("gateway.firemage.internal", SETTINGS["bluetooth"]), timeout=3) as connection:
            connection.sendall(b"\0AUTH EXTERNAL 30\r\n")
            try:
                result = connection.recv(4096)
            except ConnectionResetError:
                return {"rejected": True}
            return {"rejected": not result.startswith(b"OK ")}
    raise AssertionError("unknown hardware probe")


class Handler(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        assert 0 < length <= 65536
        try:
            result = probe(json.loads(self.rfile.read(length)))
        except subprocess.TimeoutExpired as error:
            result = {"ok": False, "error": "TimeoutExpired", "timeout": error.timeout,
                      "output": (error.stdout or b"").decode(errors="replace")[-8192:],
                      "stderr": (error.stderr or b"").decode(errors="replace")[-2048:]}
        except Exception as error:
            result = {"ok": False, "error": type(error).__name__, "message": str(error)[-2048:]}
        body = json.dumps(result).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


class Server(http.server.ThreadingHTTPServer):
    address_family = socket.AF_INET6

    def server_bind(self):
        self.socket.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 0)
        super().server_bind()


if __name__ == "__main__":
    print("FIREMAGE_HARDWARE_READY", flush=True)
    Server(("::", 10080), Handler).serve_forever()
