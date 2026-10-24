"""Small standard-library IPv6 packet builders shared by host and guest tests."""
import base64
import socket
import struct


def checksum(data):
    data += b"\0" * (len(data) & 1)
    total = sum(struct.unpack(f"!{len(data) // 2}H", data))
    while total >> 16:
        total = (total & 65535) + (total >> 16)
    return ~total & 65535


def address(value):
    return socket.inet_pton(socket.AF_INET6, value)


def ip(source, destination, protocol, payload, hops=64):
    return struct.pack("!IHBB16s16s", 6 << 28, len(payload), protocol, hops,
                       address(source), address(destination)) + payload


def transport(source, destination, protocol, payload, checksum_offset):
    pseudo = address(source) + address(destination) + struct.pack("!I3xB", len(payload), protocol)
    value = checksum(pseudo + payload) or 65535
    return payload[:checksum_offset] + struct.pack("!H", value) + payload[checksum_offset + 2:]


def udp(source, destination, source_port, destination_port, data):
    payload = struct.pack("!HHHH", source_port, destination_port, len(data) + 8, 0) + data
    return ip(source, destination, 17, transport(source, destination, 17, payload, 6))


def icmp(source, destination, kind, code, payload, hops=64):
    body = bytes([kind, code, 0, 0]) + payload
    return ip(source, destination, 58, transport(source, destination, 58, body, 2), hops)


def ethernet(source_mac, destination_mac, packet):
    protocol = b"\x86\xdd" if packet[0] >> 4 == 6 else b"\x08\x00"
    return bytes.fromhex(destination_mac.replace(":", "")) + bytes.fromhex(source_mac.replace(":", "")) + protocol + packet


def udp4(source, destination, source_port, destination_port, data):
    payload = struct.pack("!HHHH", source_port, destination_port, len(data) + 8, 0) + data
    header = struct.pack("!BBHHHBBH4s4s", 0x45, 0, len(payload) + 20, 1, 0, 64, 17, 0,
                         socket.inet_aton(source), socket.inet_aton(destination))
    return header[:10] + struct.pack("!H", checksum(header)) + header[12:] + payload


def fragments(packet, size=1024, identifier=0x12345678):
    header, payload = packet[:40], packet[40:]
    assert size % 8 == 0
    frames = []
    for offset in range(0, len(payload), size):
        piece = payload[offset:offset + size]
        fragment = struct.pack("!BBHI", header[6], 0, offset | int(offset + size < len(payload)), identifier) + piece
        changed = bytearray(header)
        changed[4:6], changed[6] = struct.pack("!H", len(fragment)), 44
        frames.append(bytes(changed) + fragment)
    return frames


def send_frames(frames):
    assert 0 < len(frames) <= 128
    with socket.socket(socket.AF_PACKET, socket.SOCK_RAW, socket.htons(3)) as channel:
        channel.bind(("eth0", 0))
        for encoded in frames:
            frame = base64.b64decode(encoded, validate=True)
            assert 14 <= len(frame) <= 1514
            assert channel.send(frame) == len(frame)
    return len(frames)


def encoded(source_mac, destination_mac, packets):
    return [base64.b64encode(ethernet(source_mac, destination_mac, packet)).decode() for packet in packets]
