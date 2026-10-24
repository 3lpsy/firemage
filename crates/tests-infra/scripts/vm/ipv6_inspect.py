"""Read actual guest addresses, routes, neighbors and managed bootstrap state."""
from pathlib import Path
import socket
import struct


def attrs(data):
    result = {}
    while data:
        assert len(data) >= 4
        length, kind = struct.unpack_from("HH", data)
        assert 4 <= length <= len(data)
        result[kind & 0x3fff] = data[4:length]
        data = data[(length + 3) & ~3:]
    return result


def dump(kind, size):
    with socket.socket(socket.AF_NETLINK, socket.SOCK_RAW, socket.NETLINK_ROUTE) as channel:
        channel.settimeout(3)
        channel.bind((0, 0))
        channel.sendto(struct.pack("IHHII", 16 + size, kind, 0x301, 19, 0) + bytes(size), (0, 0))
        rows, total = [], 0
        while True:
            data, source = channel.recvfrom(65536)
            assert source[0] == 0
            total += len(data)
            assert total <= 1024 * 1024
            while data:
                length, response, flags, sequence, _ = struct.unpack_from("IHHII", data)
                assert length >= 16 and length <= len(data) and sequence == 19 and not flags & 0x10
                payload = data[16:length]
                data = data[(length + 3) & ~3:]
                if response == 3:
                    assert not payload or struct.unpack_from("i", payload)[0] == 0
                    return rows
                assert response == kind - 2, (response, payload)
                rows.append(payload)


def inspect():
    index = socket.if_nametoindex("eth0")
    addresses, routes, neighbors = [], [], []
    for row in dump(22, 8):
        family, prefix, flags, scope, interface = struct.unpack_from("BBBBI", row)
        if interface == index and family in (socket.AF_INET, socket.AF_INET6):
            values = attrs(row[8:])
            addresses.append({"address": socket.inet_ntop(family, values.get(2, values[1])),
                              "prefix": prefix, "flags": flags, "scope": scope})
    for row in dump(26, 12):
        family, prefix, _, _, table, protocol, scope, kind, flags = struct.unpack_from("BBBBBBBBI", row)
        values = attrs(row[12:])
        if values.get(4) == struct.pack("I", index) and family in (socket.AF_INET, socket.AF_INET6):
            routes.append({"family": family, "prefix": prefix, "table": table,
                           "destination": socket.inet_ntop(family, values[1]) if 1 in values else None,
                           "gateway": socket.inet_ntop(family, values[5]) if 5 in values else None})
    for row in dump(30, 12):
        family, _, _, interface, state, flags, _ = struct.unpack_from("BBHIHBB", row)
        if interface == index and family in (socket.AF_INET, socket.AF_INET6):
            values = attrs(row[12:])
            neighbors.append({"address": socket.inet_ntop(family, values[1]), "state": state,
                              "mac": values.get(2, b"").hex(":")})
    controls = {name: Path("/proc/sys/net/ipv6/conf/eth0", name).read_text().strip()
                for name in ("accept_ra", "autoconf", "accept_redirects", "use_tempaddr", "accept_dad")}
    hosts = sorted({value[4][0] for value in socket.getaddrinfo("gateway.firemage.internal", None)})
    return {"addresses": addresses, "routes": routes, "neighbors": neighbors, "controls": controls,
            "hostname": hosts, "mac": Path("/sys/class/net/eth0/address").read_text().strip()}


def metadata_route(guest):
    payload = struct.pack("BBBBBBBBI", socket.AF_INET, 32, 0, 0, 254, 4, 253, 1, 0)
    for kind, value in ((1, socket.inet_aton("169.254.169.254")),
                         (4, struct.pack("I", socket.if_nametoindex("eth0"))),
                         (7, socket.inet_aton(guest))):
        payload += struct.pack("HH", 4 + len(value), kind) + value
    with socket.socket(socket.AF_NETLINK, socket.SOCK_RAW, socket.NETLINK_ROUTE) as channel:
        channel.settimeout(3)
        channel.bind((0, 0))
        channel.sendto(struct.pack("IHHII", 16 + len(payload), 24, 0x505, 20, 0) + payload, (0, 0))
        response = channel.recv(65536)
        assert struct.unpack_from("H", response, 4)[0] == 2
        assert struct.unpack_from("i", response, 16)[0] == 0
