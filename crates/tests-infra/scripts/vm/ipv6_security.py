"""Raw guest packets must not change identity, routes or unrelated host flows."""
from pathlib import Path
import base64
import errno
import json
import socket
import struct

from .harness import wait_for
from .ipv6 import command
from .ipv6_clients import datagram
from .ipv6_packets import address, encoded, fragments, icmp, ip, udp, udp4
from .ipv6_security_evidence import is_denied, probe
from .network_monitor import await_rows, events, summary
from .policy_routing import table_number


def route_snapshot(guest):
    tap = "fm" + guest.vm.replace("-", "")[:10]
    rows = json.loads(command("ip", "-j", "-N", "-6", "route", "show", "table", "all", "dev", tap).stdout)
    source = guest.attachment["address6"]
    assert any(row.get("dst") in (source, source + "/128")
               and table_number(row) == guest.harness.route_table
               and str(row.get("protocol")) == "242" for row in rows), "managed IPv6 route missing before security probes"
    return sorted(rows, key=lambda row: json.dumps(row, sort_keys=True))


def security(guest, peer):
    guest.policy({"mode": "unrestricted"})
    fixture = guest.fixture
    source = guest.attachment["address6"]
    tap = "fm" + guest.vm.replace("-", "")[:10]
    gateway_mac = Path(f"/sys/class/net/{tap}/address").read_text().strip()
    original_routes = route_snapshot(guest)
    original_neighbors = command("ip", "-j", "-6", "neigh", "show", "dev", tap).stdout
    with socket.socket(socket.AF_INET6, socket.SOCK_DGRAM) as receiver:
        receiver.bind((fixture.host6, 0))
        receiver.settimeout(1)
        port = receiver.getsockname()[1]
        payload = b"ipv6-identity-proof"
        valid = udp(source, fixture.host6, 29871, port, payload)
        _send(guest, encoded(guest.attachment["mac"], gateway_mac, [valid]))
        assert receiver.recv(4096) == payload, "valid raw IPv6 control failed"
        denied = [encoded("02:ee:ee:ee:ee:ee", gateway_mac, [valid]),
                  encoded(guest.attachment["mac"], gateway_mac,
                          [udp(peer.attachment["address6"], fixture.host6, 29871, port, payload)])]
        for frames in denied:
            before = summary(guest.harness, guest.vm)["denied_packets"]
            _send(guest, frames)
            _empty(receiver)
            wait_for("spoofed IPv6 drop counter", lambda: summary(guest.harness, guest.vm)["denied_packets"] > before)
        control = [icmp(source, "ff02::1", 134, 0, bytes(12), 255),
                   icmp(source, fixture.gateway6, 135, 0, bytes(4) + address(fixture.gateway6), 255),
                   icmp(source, fixture.gateway6, 136, 0, bytes(4) + address(fixture.gateway6), 255),
                   icmp(source, fixture.gateway6, 137, 0, bytes(4) + address(peer.attachment["address6"]) + address(fixture.host6), 255),
                   udp(source, "ff02::1", 29871, port, payload)]
        routing = ip(source, fixture.host6, 43, bytes([17, 0, 0, 0]) + bytes(4) + valid[40:])
        labels = ["Router Advertisement (134)", "Neighbor Solicitation (135)",
                  "Neighbor Advertisement (136)", "Redirect (137)", "multicast UDP", "routing header"]
        groups = list(zip(labels, [[packet] for packet in control + [routing]]))
        groups.append(("fragmented Neighbor Solicitation (135)", fragments(
            icmp(source, fixture.gateway6, 135, 0,
                 bytes(4) + address(fixture.gateway6) + bytes(24), 255), size=24)))
        for label, group in groups:
            before = summary(guest.harness, guest.vm)
            frames = encoded(guest.attachment["mac"], gateway_mac, group)
            with probe(guest, label, frames, before) as receipt:
                _send(guest, frames)
                _empty(receiver)
                wait_for(f"{label} drop counter", lambda: is_denied(guest, receipt))
    if not guest.attachment.get("address"):
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as receiver:
            receiver.bind((fixture.host4, 0))
            receiver.settimeout(1)
            before = summary(guest.harness, guest.vm)["denied_packets"]
            _send(guest, encoded(guest.attachment["mac"], gateway_mac,
                [udp4("198.19.253.254", fixture.host4, 29871, receiver.getsockname()[1], b"disabled-family")]))
            _empty(receiver)
            wait_for("disabled IPv4 family drop", lambda: summary(guest.harness, guest.vm)["denied_packets"] > before)
    assert route_snapshot(guest) == original_routes
    assert command("ip", "-j", "-6", "neigh", "show", "dev", tap).stdout == original_neighbors
    await_rows(guest.harness, guest.vm, "IPv6 spoof NFLOG row", lambda row:
               row.get("src") in (source, peer.attachment["address6"]), kind="drop", verdict="denied")
    guest.policy({"mode": "isolated"})
    _quoted_errors(guest, peer, gateway_mac)


def _send(guest, frames):
    result = guest.call({"kind": "packets", "frames": frames})
    assert result == {"ok": True, "sent": len(frames)}, result


def _empty(receiver):
    try:
        packet = receiver.recv(65535)
        raise AssertionError(f"denied IPv6 traffic reached host: {len(packet)} bytes")
    except TimeoutError:
        pass


def _quoted_errors(guest, peer, gateway_mac):
    current, other = guest.add("udp", 10053), peer.add("udp", 10053)
    try:
        with datagram(current["host"], current["port"], b"quote-current"), datagram(other["host"], other["port"], b"quote-other"):
            current_peer = guest.call({"kind": "udp-peer"})["peers"]["ipv6"]
            other_peer = peer.call({"kind": "udp-peer"})["peers"]["ipv6"]
            gateway = guest.fixture.gateway6
            source = guest.attachment["address6"]
            valid_quote = udp(gateway, source, current_peer[1], 10053, b"quote-current")
            wrong_quote = udp(gateway, peer.attachment["address6"], other_peer[1], 10053, b"quote-other")
            valid = icmp(source, gateway, 2, 0, struct.pack("!I", 1280) + valid_quote)
            forged = icmp(source, gateway, 2, 0, struct.pack("!I", 1280) + wrong_quote)
            with socket.socket(socket.AF_INET6, socket.SOCK_RAW, socket.IPPROTO_ICMPV6) as observer:
                observer.bind((gateway, 0))
                observer.settimeout(1)
                before = summary(guest.harness, guest.vm)["denied_packets"]
                _send(guest, encoded(guest.attachment["mac"], gateway_mac, [forged]))
                _empty(observer)
                wait_for("forged quoted-flow guard drop", lambda: summary(guest.harness, guest.vm)["denied_packets"] > before)
                _send(guest, encoded(guest.attachment["mac"], gateway_mac, [valid]))
                received = observer.recv(65535)
                assert received[0] == 2 and valid_quote in received, "valid related error was blocked"
                # The admitted PTB reports EMSGSIZE to the host UDP relay and can close its lease.
                with datagram(current["host"], current["port"], b"quote-incoming"):
                    current_peer = guest.call({"kind": "udp-peer"})["peers"]["ipv6"]
                    incoming_quote = udp(source, gateway, 10053, current_peer[1], b"quote-incoming")
                    _incoming_error(guest, incoming_quote, True)
                    valid_quote = udp(gateway, source, current_peer[1], 10053, b"quote-incoming")
                    valid = icmp(source, gateway, 2, 0, struct.pack("!I", 1280) + valid_quote)
                    guest.remove(current["id"])
                    before = summary(guest.harness, guest.vm)["denied_packets"]
                    _send(guest, encoded(guest.attachment["mac"], gateway_mac, [valid]))
                    _empty(observer)
                    wait_for("revoked ICMP lease drop", lambda: summary(guest.harness, guest.vm)["denied_packets"] > before)
                    _incoming_error(guest, incoming_quote, False)
    finally:
        if current["id"] in guest.maps:
            guest.remove(current["id"])
        peer.remove(other["id"])


def _incoming_error(guest, quoted, admitted):
    source = "fe80::a" if admitted else "fe80::b"
    destination = guest.attachment["address6"]
    packet = icmp(source, destination, 2, 0, struct.pack("!I", 1280) + quoted)
    if not hasattr(guest, "incoming_icmp_probes"):
        guest.incoming_icmp_probes = []
    receipt = {"source": source, "destination": destination, "expected_denied": 0 if admitted else 1,
               "packet": base64.b64encode(packet).decode(), "verified": False}
    guest.incoming_icmp_probes.append(receipt)
    assert guest.call({"kind": "icmp-open"})["ok"]
    try:
        with socket.socket(socket.AF_INET6, socket.SOCK_RAW, socket.IPPROTO_RAW) as sender:
            sender.setsockopt(socket.IPPROTO_IPV6, getattr(socket, "IPV6_HDRINCL", 36), 1)
            try:
                assert sender.sendto(packet, (guest.attachment["address6"], 0)) == len(packet)
            except OSError as error:
                receipt["send_errno"] = error.errno
                if admitted or error.errno != errno.EPERM:
                    raise
        result = guest.call({"kind": "icmp-read"})
        receipt["guest_result"] = result
        assert result["ok"], result
        if admitted:
            assert result.get("source") == source and base64.b64decode(result["data"], validate=True) == packet[40:], receipt
        else:
            assert result.get("empty"), f"revoked incoming ICMP lease reached guest: {receipt}"
    finally:
        assert guest.call({"kind": "icmp-close"})["ok"]


def verify_incoming_errors(guest):
    """Verify exact probe counts after monitoring shutdown drains NFLOG and flushes flow buckets."""
    probes = guest.incoming_icmp_probes
    assert len(probes) == 2 and {item["expected_denied"] for item in probes} == {0, 1}, probes
    for receipt in probes:
        rows = events(guest.harness, guest.vm, kind="drop,flow", q=receipt["source"], limit=1000)
        assert len(rows) < 1000, f"incoming ICMP evidence was truncated: {receipt}"
        # Flow rows normalize src/dst to guest/remote, regardless of packet direction.
        matching = [row for row in rows if row.get("proto") == "icmp"
                    and row.get("src") == receipt["destination"] and row.get("dst") == receipt["source"]
                    and row.get("kind") in ("drop", "flow")]
        receipt["events"] = matching
        counts = [(row.get("detail") or {}).get("packets" if row["kind"] == "drop" else "denied_packets", 0)
                  for row in matching]
        assert all(type(count) is int and count >= 0 for count in counts), receipt
        receipt["observed_denied"] = sum(counts)
        assert receipt["observed_denied"] == receipt["expected_denied"], f"incoming ICMP denial count mismatch: {receipt}"
        receipt["verified"] = True
