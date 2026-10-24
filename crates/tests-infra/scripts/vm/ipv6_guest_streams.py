"""Keep guest connections open across host-side policy changes."""
import base64
import socket
import ssl

CONNECTIONS = {}


def exact(channel, length):
    data = bytearray()
    while len(data) < length:
        part = channel.recv(length - len(data))
        assert part, "connection closed"
        data.extend(part)
    return bytes(data)


def headers(channel):
    data = bytearray()
    while not data.endswith(b"\r\n\r\n"):
        assert len(data) < 32768, "oversized response headers"
        data.extend(exact(channel, 1))
    return bytes(data)


def websocket(action):
    host, port = action["host"], action["port"]
    authority = f"[{host}]:{port}" if ":" in host else f"{host}:{port}"
    channel = socket.create_connection((action["gateway"], 3128), timeout=10)
    try:
        if action.get("tls"):
            channel.sendall(f"CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n\r\n".encode())
            response = headers(channel)
            assert response.split()[1] == b"200", response
            context = ssl.create_default_context(cafile="/firemage/input/firemage/ca.pem")
            channel = context.wrap_socket(channel, server_hostname=host)
        target = "/allowed/websocket" if action.get("tls") else f"http://{authority}/allowed/websocket"
        channel.sendall((f"GET {target} HTTP/1.1\r\nHost: {authority}\r\nConnection: Upgrade\r\n"
                         "Upgrade: websocket\r\nSec-WebSocket-Version: 13\r\n"
                         "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nAuthorization: guest-value\r\n\r\n").encode())
        response = headers(channel)
        assert response.split()[1] == b"101", response
        return channel
    except BaseException:
        channel.close()
        raise


def exchange(channel, payload, framed):
    if framed:
        assert len(payload) <= 125
        mask = b"mask"
        channel.sendall(bytes([0x82, 0x80 | len(payload)]) + mask + bytes(
            value ^ mask[index % 4] for index, value in enumerate(payload)))
        assert exact(channel, 2) == bytes([0x82, len(payload)])
    else:
        channel.sendall(payload)
    result = exact(channel, len(payload))
    assert result == payload, result
    return result


def streams(action):
    key, kind = action["name"], action["kind"]
    assert len(key) <= 64
    if kind == "stream-open":
        assert key not in CONNECTIONS and len(CONNECTIONS) < 32
        framed = action.get("websocket", False)
        channel = websocket(action) if framed else socket.create_connection((action["host"], action["port"]), timeout=5)
        channel.settimeout(3)
        try:
            exchange(channel, b"held-stream", framed)
        except BaseException:
            channel.close()
            raise
        CONNECTIONS[key] = (channel, framed)
        return {"ok": True}
    channel, framed = CONNECTIONS[key]
    if kind == "stream-close":
        channel.close()
        del CONNECTIONS[key]
        return {"ok": True}
    if kind == "stream-eof":
        try:
            data = channel.recv(1)
            return {"ok": True, "closed": not data}
        except (ConnectionResetError, BrokenPipeError, ssl.SSLEOFError):
            return {"ok": True, "closed": True}
    assert kind == "stream-exchange"
    payload = base64.b64decode(action.get("data", "cmV2b2tlLXRlc3Q="), validate=True)
    assert 0 < len(payload) <= 1024
    return {"ok": True, "data": base64.b64encode(exchange(channel, payload, framed)).decode()}
