"""Host clients for bounded published TCP, UDP, HTTP and WebSocket probes."""
import base64
import hashlib
import http.client as httplib
import socket
import ssl


def stream(port, ca=None, hostname="app.example.test"):
    connection = socket.create_connection(("127.0.0.1", port), timeout=5)
    if ca is not None:
        context = ssl.create_default_context(cafile=ca)
        context.set_alpn_protocols(["http/1.1"])
        connection = context.wrap_socket(connection, server_hostname=hostname)
    connection.settimeout(8)
    return connection


def http(port, path="/", hostname="app.example.test", ca=None):
    with stream(port, ca, hostname) as connection:
        connection.sendall(f"GET {path} HTTP/1.1\r\nHost: {hostname}\r\nConnection: close\r\n\r\n".encode())
        response = httplib.HTTPResponse(connection)
        response.begin()
        payload = response.read(8192)
        assert len(payload) < 8192, "unexpected oversized fixture response"
        return response.status, payload


def echo(port, payload=b"ssh-like-stream\x00\xff"):
    connection = stream(port)
    connection.sendall(payload)
    output = bytearray()
    while len(output) < len(payload):
        data = connection.recv(len(payload) - len(output))
        assert data, "TCP echo closed early"
        output.extend(data)
    assert bytes(output) == payload, output
    return connection


def udp(port, payload):
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as connection:
        connection.settimeout(5)
        connection.connect(("127.0.0.1", port))
        connection.send(payload)
        assert connection.recv(65535) == payload, "UDP payload changed"


def is_unavailable(port, ca=None, hostname="app.example.test"):
    try:
        status, _ = http(port, ca=ca, hostname=hostname)
        return status >= 400
    except (OSError, httplib.HTTPException, ssl.SSLError):
        return True


def ensure_closed(connection):
    connection.settimeout(5)
    try:
        assert connection.recv(1) == b"", "revoked stream remained usable"
    except (ConnectionResetError, BrokenPipeError):
        pass
    finally:
        connection.close()


def websocket(port, ca=None):
    websocket_session(port, ca).close()


def websocket_session(port, ca=None, hostname="app.example.test"):
    payload = b"service-websocket-ok"
    key = "dGhlIHNhbXBsZSBub25jZQ=="
    request = (f"GET /ws HTTP/1.1\r\nHost: {hostname}\r\nConnection: Upgrade\r\n"
               f"Upgrade: websocket\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n").encode()
    connection = stream(port, ca, hostname)
    try:
        connection.sendall(request + _frame(payload))
        received = bytearray()
        while b"\r\n\r\n" not in received:
            data = connection.recv(4096)
            assert data, "upgrade closed before response"
            received.extend(data)
            assert len(received) < 32768, "unbounded upgrade response"
        header, data = bytes(received).split(b"\r\n\r\n", 1)
        assert header.startswith(b"HTTP/1.1 101"), header
        accept = base64.b64encode(hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest())
        assert accept.lower() in header.lower(), header
        _echo_frame(connection, payload, data)
        return connection
    except BaseException:
        connection.close()
        raise


def websocket_echo(connection, payload):
    connection.sendall(_frame(payload))
    _echo_frame(connection, payload)


def _frame(payload):
    assert len(payload) <= 125
    mask = b"mask"
    return bytes([0x82, 0x80 | len(payload)]) + mask + bytes(byte ^ mask[i % 4] for i, byte in enumerate(payload))


def _echo_frame(connection, payload, data=b""):
    expected = bytes([0x82, len(payload)]) + payload
    while len(data) < len(expected):
        more = connection.recv(len(expected) - len(data))
        assert more, "upgrade lost buffered frame or unrelated route was revoked"
        data += more
    assert data == expected, data
