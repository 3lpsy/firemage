"""Guest-side SOCKS protocol and packet isolation checks for the real VM suite."""
import json
from pathlib import Path
import socket
import struct
import time


def exact(stream, length):
    result = b""
    while len(result) < length:
        data = stream.recv(length - len(result))
        assert data, "unexpected SOCKS control EOF"
        result += data
    return result


def address(host, port):
    try:
        encoded = b"\x01" + socket.inet_aton(host)
    except OSError:
        try:
            encoded = b"\x04" + socket.inet_pton(socket.AF_INET6, host)
        except OSError:
            encoded = b"\x03" + bytes([len(host)]) + host.encode()
    return encoded + struct.pack("!H", port)


def read_address(stream):
    kind = exact(stream, 1)[0]
    if kind == 1:
        host = socket.inet_ntoa(exact(stream, 4))
    elif kind == 3:
        host = exact(stream, exact(stream, 1)[0]).decode()
    elif kind == 4:
        host = socket.inet_ntop(socket.AF_INET6, exact(stream, 16))
    else:
        raise AssertionError(f"unexpected address family {kind}")
    return host, struct.unpack("!H", exact(stream, 2))[0]


def command(gateway, port, kind, host, target_port):
    stream = socket.create_connection((gateway, port), timeout=5)
    try:
        stream.sendall(b"\x05\x01\x00")
        assert exact(stream, 2) == b"\x05\x00"
        stream.sendall(bytes([5, kind, 0]) + address(host, target_port))
        version, reply, reserved = exact(stream, 3)
        assert version == 5 and reserved == 0
        endpoint = read_address(stream)
        return stream, reply, endpoint
    except BaseException:
        stream.close()
        raise


def blocked(sock, packet, destination):
    sock.sendto(packet, destination)
    try:
        data, _ = sock.recvfrom(65535)
    except TimeoutError:
        return
    raise AssertionError(f"unauthorized UDP response {data!r}")


def verify(config):
    gateway, listener = config["gateway"], config["listener"]
    target, tcp, udp = config["target"], config["tcp"], config["udp"]
    family = socket.AF_INET6 if ":" in gateway else socket.AF_INET
    unspecified = "::" if family == socket.AF_INET6 else "0.0.0.0"
    with socket.socket(family, socket.SOCK_DGRAM) as datagram:
        datagram.bind((unspecified, 0))
        datagram.settimeout(1)
        blocked(datagram, b"direct-bypass", (target, udp))
        control, reply, _ = command(gateway, listener, 2, target, tcp)
        control.close()
        assert reply == 7, f"BIND was not rejected: {reply}"
        control, reply, _ = command(gateway, listener, 1, target, udp)
        control.close()
        assert reply != 0, "unmatched TCP destination accepted"
        control, reply, _ = command(gateway, listener, 1, target, tcp)
        with control:
            assert reply == 0
            control.sendall(b"tcp-through-socks")
            assert exact(control, 17) == b"tcp-through-socks"
        deadline = time.monotonic() + 140
        while True:
            control, reply, relay = command(gateway, listener, 3, unspecified, 0)
            if reply == 0:
                break
            control.close()
            assert time.monotonic() < deadline, "UDP startup hold never cleared"
            time.sleep(1)
        with control:
            destinations = [(target, udp), ("one.acceptance.invalid", udp),
                            ("two.acceptance.invalid", udp)]
            for index, destination in enumerate(destinations):
                payload = f"udp-child-{index}".encode()
                packet = b"\0\0\0" + address(*destination) + payload
                datagram.sendto(packet, relay)
                response, peer = datagram.recvfrom(65535)
                assert peer[:2] == relay and response == packet, (peer, response)
            packet = b"\0\0\0" + address(target, udp) + b"pinned"
            with socket.socket(family, socket.SOCK_DGRAM) as wrong:
                wrong.settimeout(1)
                blocked(wrong, packet, relay)
            blocked(datagram, b"\0\0\1" + packet[3:], relay)
            blocked(datagram, b"\0\0\0" + address(target, tcp) + b"unmatched", relay)
            print(f"FIREMAGE_SOCKS_READY {relay[0]} {relay[1]}", flush=True)
            # Keep the association live until the host removes its policy rules.
            control.settimeout(90)
            assert control.recv(1) == b"", "policy replacement left the control stream open"
        blocked(datagram, packet, relay)
        print("FIREMAGE_SOCKS_REVOKED", flush=True)
    Path("/firemage/output/result").write_text("socks-ok\n")


if __name__ == "__main__":
    config = json.loads(Path("/firemage/input/socks-config.json").read_text())
    if config.get("lifecycle"):
        from socks_lifecycle_guest import verify as lifecycle
        lifecycle(config)
    elif config.get("attacker"):
        family = socket.AF_INET6 if ":" in config["gateway"] else socket.AF_INET
        with socket.socket(family, socket.SOCK_DGRAM) as datagram:
            datagram.settimeout(2)
            packet = b"\0\0\0" + address(config["target"], config["udp"]) + b"other-vm"
            blocked(datagram, packet, tuple(config["relay"]))
        Path("/firemage/output/result").write_text("source-isolation-ok\n")
    else:
        verify(config)
