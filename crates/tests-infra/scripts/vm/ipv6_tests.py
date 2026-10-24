"""Unprivileged protocol checks for the raw-packet acceptance fixtures."""
import base64
import errno
import io
import json
from pathlib import Path
import socket
import socketserver
import struct
import sys
import tempfile
import unittest
from types import SimpleNamespace
from unittest.mock import MagicMock, patch

from . import ipv6_security
from . import ipv6_security_evidence as evidence
from .ipv6_inspect import attrs, dump
from .ipv6_packets import address, checksum, ethernet, fragments, icmp, udp, udp4
from .ipv6_proxy_hosts import DnsHandler, Running
from .ipv6_socks import Socks, read


class Packets(unittest.TestCase):
    def test_udp_ipv6_pseudo_header_and_fragment_reassembly(self):
        payload = bytes(range(256)) * 9
        packet = udp("fd00::2", "fd00::1", 12345, 9999, payload)
        self.assertEqual(struct.unpack("!IHBB", packet[:8]), (6 << 28, len(payload) + 8, 17, 64))
        self.assertEqual(packet[8:40], address("fd00::2") + address("fd00::1"))
        pseudo = packet[8:40] + struct.pack("!I3xB", len(packet) - 40, 17)
        self.assertEqual(checksum(pseudo + packet[40:]), 0)
        rebuilt = bytearray()
        parts = fragments(packet)
        for index, part in enumerate(parts):
            protocol, reserved, offset, identifier = struct.unpack("!BBHI", part[40:48])
            self.assertEqual((protocol, reserved, identifier), (17, 0, 0x12345678))
            self.assertEqual(offset & ~7, len(rebuilt))
            self.assertEqual(offset & 1, int(index < len(parts) - 1))
            self.assertEqual(part[6], 44)
            self.assertEqual(struct.unpack("!H", part[4:6])[0], len(part) - 40)
            rebuilt.extend(part[48:])
        self.assertEqual(bytes(rebuilt), packet[40:])

    def test_quoted_icmp_checksum_and_wire_ethertype(self):
        quoted = udp("fd00::1", "fd00::2", 1111, 2222, b"quoted")
        packet = icmp("fd00::2", "fd00::1", 2, 0, struct.pack("!I", 1280) + quoted)
        pseudo = packet[8:40] + struct.pack("!I3xB", len(packet) - 40, 58)
        self.assertEqual(checksum(pseudo + packet[40:]), 0)
        self.assertEqual(packet[44:48], struct.pack("!I", 1280))
        self.assertEqual(packet[48:], quoted)
        frame = ethernet("02:00:00:00:00:02", "02:00:00:00:00:01", packet)
        self.assertEqual(frame[:14], bytes.fromhex("02000000000102000000000286dd"))

    def test_disabled_ipv4_probe_has_valid_header(self):
        packet = udp4("198.18.0.2", "198.18.0.1", 1111, 2222, b"negative")
        self.assertEqual(checksum(packet[:20]), 0)
        self.assertEqual(struct.unpack("!H", packet[2:4])[0], len(packet))
        self.assertEqual(packet[20:28], struct.pack("!HHHH", 1111, 2222, 16, 0))
        self.assertEqual(ethernet("02:00:00:00:00:02", "02:00:00:00:00:01", packet)[12:14], b"\x08\x00")


class Netlink(unittest.TestCase):
    def test_aligned_attributes_and_malformed_lengths(self):
        encoded = struct.pack("HH", 5, 1) + b"x\0\0\0" + struct.pack("HHI", 8, 4, 3)
        self.assertEqual(attrs(encoded), {1: b"x", 4: struct.pack("I", 3)})
        for malformed in (b"x", struct.pack("HH", 3, 1), struct.pack("HH", 8, 1)):
            with self.assertRaises(AssertionError):
                attrs(malformed)

    def test_read_actual_kernel_dump_without_mutations(self):
        self.assertTrue(dump(22, 8), "kernel returned no loopback address")
        self.assertTrue(dump(26, 12), "kernel returned no local route")
        self.assertIsInstance(dump(30, 12), list)


class DnsProtocol(unittest.TestCase):
    def query(self, name, kind):
        question = b"".join(bytes([len(label)]) + label.encode() for label in name.split(".")) + b"\0" + struct.pack("!HH", kind, 1)
        request = struct.pack("!6H", 31, 0x100, 1, 0, 0, 0) + question
        replies = []
        handler = object.__new__(DnsHandler)
        handler.server = SimpleNamespace(records={"mixed.test": ["198.18.0.1", "fd00::1"]}, queries=[])
        handler.client_address = ("127.0.0.1", 12345)
        handler.request = request, SimpleNamespace(sendto=lambda data, peer: replies.append((data, peer)))
        handler.handle()
        self.assertEqual(len(replies), 1)
        self.assertEqual(replies[0][1], handler.client_address)
        self.assertEqual(handler.server.queries, [(name, kind)])
        return replies[0][0], len(question)

    def test_distinct_a_and_aaaa_answers(self):
        for kind, family, address in ((1, socket.AF_INET, "198.18.0.1"), (28, socket.AF_INET6, "fd00::1")):
            response, length = self.query("mixed.test", kind)
            self.assertEqual(struct.unpack("!6H", response[:12]), (31, 0x8180, 1, 1, 0, 0))
            self.assertEqual(response[12 + length + 12:], socket.inet_pton(family, address))

    def test_unknown_name_is_nxdomain(self):
        response, length = self.query("absent.test", 28)
        self.assertEqual(struct.unpack("!6H", response[:12]), (31, 0x8183, 1, 0, 0, 0))
        self.assertEqual(len(response), 12 + length)


class IncomingIcmp(unittest.TestCase):
    def test_output_denial_requires_eperm_and_absent_guest_packet(self):
        for admitted, error, empty in ((False, errno.EPERM, True), (True, errno.EPERM, True),
                (False, errno.EACCES, True), (False, errno.EPERM, False)):
            with self.subTest(admitted=admitted, error=error, empty=empty):
                calls = []
                def call(action):
                    calls.append(action["kind"])
                    return {"ok": True, "empty": empty}
                guest = SimpleNamespace(attachment={"address6": "fd12::2"}, harness=object(), vm="fixture", call=call)
                sender = MagicMock()
                sender.__enter__.return_value = sender
                sender.sendto.side_effect = OSError(error, "kernel rejected packet")
                with patch.object(ipv6_security.socket, "socket", return_value=sender):
                    if not admitted and error == errno.EPERM and empty:
                        ipv6_security._incoming_error(guest, b"quoted-flow", admitted)
                        self.assertEqual(guest.incoming_icmp_probes[0]["expected_denied"], 1)
                    else:
                        with self.assertRaises(OSError if admitted or error != errno.EPERM else AssertionError):
                            ipv6_security._incoming_error(guest, b"quoted-flow", admitted)
                    self.assertEqual(calls[-1], "icmp-close")

    def test_admission_requires_exact_guest_packet_and_ignores_aggregate_counter_noise(self):
        packet = icmp("fe80::a", "fd12::2", 2, 0, struct.pack("!I", 1280) + b"quoted-flow")
        for source, payload in (("fe80::a", packet[40:]), ("fe80::b", packet[40:]), ("fe80::a", b"wrong")):
            with self.subTest(source=source, payload=payload):
                def call(action):
                    return {"ok": True, "source": source, "data": base64.b64encode(payload).decode()}
                guest = SimpleNamespace(attachment={"address6": "fd12::2"}, harness=object(), vm="fixture", call=call)
                sender = MagicMock()
                sender.__enter__.return_value = sender
                sender.sendto.return_value = len(packet)
                with patch.object(ipv6_security.socket, "socket", return_value=sender), \
                        patch.object(ipv6_security, "summary", side_effect=AssertionError("unscoped counter read")):
                    if source == "fe80::a" and payload == packet[40:]:
                        ipv6_security._incoming_error(guest, b"quoted-flow", True)
                    else:
                        with self.assertRaises(AssertionError):
                            ipv6_security._incoming_error(guest, b"quoted-flow", True)

    def test_drained_probe_counts_ignore_other_flows_and_reject_missing_or_duplicate_drops(self):
        for admitted_count, denied_count, duplicate in ((0, 1, False), (1, 1, False),
                (0, 0, False), (0, 2, False), (0, 1, True)):
            with self.subTest(admitted=admitted_count, denied=denied_count, duplicate=duplicate):
                guest = SimpleNamespace(harness=object(), vm="fixture", incoming_icmp_probes=[
                    {"source": "fe80::a", "destination": "fd12::2", "expected_denied": 0},
                    {"source": "fe80::b", "destination": "fd12::2", "expected_denied": 1}])
                allowed = {"kind": "flow", "proto": "icmp", "src": "fd12::2", "dst": "fe80::a",
                           "detail": {"packets": 1, "denied_packets": admitted_count}}
                denied = {"kind": "drop", "proto": "icmp", "src": "fd12::2", "dst": "fe80::b",
                          "detail": {"packets": denied_count}}
                rows = [allowed, denied, {**denied, "src": "fd12::3"}, {**denied, "proto": "tcp"},
                        {**denied, "dst": "fe80::bad"}]
                if duplicate:
                    rows.append(dict(denied))
                def list_events(harness, vm, *, kind, q, limit):
                    self.assertEqual(kind, "drop,flow")
                    self.assertIn(q, ("fe80::a", "fe80::b"))
                    self.assertEqual(limit, 1000)
                    return rows
                with patch.object(ipv6_security, "events", side_effect=list_events):
                    if (admitted_count, denied_count, duplicate) == (0, 1, False):
                        ipv6_security.verify_incoming_errors(guest)
                        self.assertTrue(all(item["verified"] for item in guest.incoming_icmp_probes))
                    else:
                        with self.assertRaisesRegex(AssertionError, "denial count mismatch"):
                            ipv6_security.verify_incoming_errors(guest)


class SecurityEvidence(unittest.TestCase):
    def test_diagnostic_commands_enforce_output_and_time_limits(self):
        with patch.object(evidence, "MAX_TABLE", 16):
            with self.assertRaisesRegex(AssertionError, "output exceeded"):
                evidence._json_command(sys.executable, "-c", "print('x' * 100)")
        with patch.object(evidence, "READ_TIMEOUT", 0.1):
            with self.assertRaisesRegex(AssertionError, "timed out"):
                evidence._json_command(sys.executable, "-c", "import time; time.sleep(10)")

    def test_diagnostic_summary_has_short_timeout_and_response_cap(self):
        harness = SimpleNamespace(base="http://fixture", token="fixture", opener=MagicMock())
        harness.opener.open.return_value = io.BytesIO(b"x" * 100)
        guest = SimpleNamespace(vm="fixture", harness=harness)
        with patch.object(evidence, "MAX_TABLE", 16):
            with self.assertRaisesRegex(AssertionError, "summary exceeded"):
                evidence._summary(guest)
        self.assertEqual(harness.opener.open.call_args.kwargs["timeout"], 3)

    def test_timeout_remains_a_failure_and_retains_last_summary(self):
        with tempfile.TemporaryDirectory() as directory:
            guest = SimpleNamespace(vm="fixture", harness=SimpleNamespace(results=Path(directory)))
            before = {"denied_packets": 7, "detail": {"dropped": 0}}
            last = {"denied_packets": 7, "detail": {"dropped": 1}}
            with patch.object(evidence, "_snapshot", return_value={"nft_tables": {"denied": 8}}), \
                    patch.object(evidence, "_capture", side_effect=OSError("capture unavailable")), \
                    patch.object(evidence, "summary", return_value=last):
                with self.assertRaisesRegex(AssertionError, "original denial timeout"):
                    with evidence.probe(guest, "Neighbor Advertisement (136)", [], before) as receipt:
                        self.assertFalse(evidence.is_denied(guest, receipt))
                        raise AssertionError("original denial timeout")
            report = json.loads(next(Path(directory).glob("*.json")).read_text())
            self.assertFalse(report["verified"])
            self.assertEqual(report["before_summary"], before)
            self.assertEqual(report["last_summary"], last)
            self.assertIn("capture unavailable", report["diagnostic_errors"][0])
            self.assertEqual(guest.security_probes["failure"], report)

    def test_retained_probe_budget_trims_details_and_keeps_failure(self):
        guest = SimpleNamespace(vm="fixture")
        receipt = {"probe": "NA136", "vm": guest.vm, "verified": True, "frames": ["Zg=="],
                   "probe_started_at_ns": 10, "probe_finished_at_ns": 20,
                   "before_summary": {"denied_packets": 2}, "last_summary": {"denied_packets": 2},
                   "after": {"summary": {"denied_packets": 2}, "nft_tables": {"large": "x" * 4096}},
                   "diagnostic_errors": []}
        for _ in range(9):
            evidence._retain(guest, receipt)
        self.assertEqual(len(guest.security_probes["passed"]), 7)
        self.assertEqual(guest.security_probes["passed_omitted"], 2)
        self.assertEqual(guest.security_probes["passed"][0]["frames"], ["Zg=="])
        self.assertNotIn("after", guest.security_probes["passed"][0])
        receipt.update(verified=False, failure="AssertionError: original denial timeout")
        with patch.object(evidence, "MAX_REPORT", 1024):
            evidence._retain(guest, receipt)
        failure = guest.security_probes["failure"]
        self.assertNotIn("nft_tables", failure["after"])
        self.assertIn("raw nft snapshots omitted", failure["diagnostic_errors"][0])
        self.assertLessEqual(len(json.dumps(failure, indent=2).encode()), 1024)
        receipt["before_summary"]["oversized"] = "x" * 4096
        with patch.object(evidence, "MAX_REPORT", 1024):
            evidence._retain(guest, receipt)
        failure = guest.security_probes["failure"]
        self.assertEqual(failure["failure"], "AssertionError: original denial timeout")
        self.assertIn("retention: AssertionError", failure["diagnostic_errors"][0])
        self.assertLess(len(json.dumps(failure)), 1024)

    def test_collection_and_write_failures_do_not_replace_probe_error(self):
        guest = SimpleNamespace(vm="fixture", harness=SimpleNamespace(results=Path("/unused")))
        with patch.object(evidence, "_snapshot", side_effect=ValueError("snapshot failed")), \
                patch.object(evidence, "_capture", side_effect=ValueError("pcap failed")), \
                patch.object(evidence, "_save", side_effect=OSError("write failed")):
            with self.assertRaisesRegex(AssertionError, "security assertion"):
                with evidence.probe(guest, "NA", [], {"denied_packets": 0}) as receipt:
                    raise AssertionError("security assertion")
        self.assertEqual(len(receipt["diagnostic_errors"]), 4)

    def test_exact_ethernet_capture_matches_require_full_frames_and_probe_interval(self):
        frame = ethernet("02:00:00:00:00:02", "02:00:00:00:00:01",
                         icmp("fd00::2", "fd00::1", 136, 0, bytes(20), 255))
        encoded = [base64.b64encode(frame).decode()]
        header = bytes.fromhex("d4c3b2a1") + struct.pack("<HHIIII", 2, 4, 0, 0, 1514, 1)
        def record(second, payload=frame, original=len(frame)):
            return struct.pack("<IIII", second, 0, len(payload), original) + payload
        data = header + record(1) + record(2) + record(2, frame[:-1])
        self.assertEqual(evidence._pcap_matches(data, encoded, 1_500_000_000, 2_500_000_000),
                         [{"frame_index": 0, "observed_at_ns": 2_000_000_000}])
        for malformed in (data[:-1], header + b"partial", data[:20] + struct.pack("<I", 101) + data[24:]):
            with self.subTest(malformed=malformed[:24]), self.assertRaises(AssertionError):
                evidence._pcap_matches(malformed, encoded, 0, 3_000_000_000)

    def test_malformed_capture_is_saved_before_decoder_failure(self):
        with tempfile.TemporaryDirectory() as directory:
            harness = SimpleNamespace(base="http://fixture", token="fixture", opener=MagicMock())
            harness.opener.open.return_value = io.BytesIO(b"malformed pcap")
            guest = SimpleNamespace(vm="fixture", harness=harness)
            receipt = {"frames": [], "probe_started_at_ns": 0, "probe_finished_at_ns": 1}
            path = Path(directory) / "capture.pcap"
            with self.assertRaisesRegex(AssertionError, "truncated pcap"):
                evidence._capture(guest, receipt, path)
            self.assertEqual(path.read_bytes(), b"malformed pcap")


class SocksProtocol(unittest.TestCase):
    def test_authenticated_numeric_relay_over_crossed_families(self):
        class Echo(socketserver.BaseRequestHandler):
            def handle(self):
                self.request.settimeout(5)
                while data := self.request.recv(4096):
                    self.request.sendall(data)

        class EchoServer(socketserver.ThreadingTCPServer):
            daemon_threads = True

        for kind, family, host, proxy_host in ((1, socket.AF_INET, "127.0.0.1", "::1"),
                                               (4, socket.AF_INET6, "::1", "127.0.0.1")):
            EchoServer.address_family = family
            with Running(EchoServer((host, 0), Echo)) as origin:
                port = origin.server_address[1]
                fixture = SimpleNamespace(host4="127.0.0.1", host6="::1", origin6="::1",
                                          port=port, tls_port=port, echo_port=port)
                with Running(Socks(proxy_host, fixture)) as proxy:
                    with socket.create_connection(proxy.server_address[:2], timeout=5) as channel:
                        channel.sendall(b"\x05\x01\x02")
                        self.assertEqual(read(channel, 2), b"\x05\x02")
                        channel.sendall(b"\x01\x04ipv6\x0cproxy-secret")
                        self.assertEqual(read(channel, 2), b"\x01\x00")
                        channel.sendall(bytes([5, 1, 0, kind]) + socket.inet_pton(family, host)
                                        + struct.pack("!H", port))
                        self.assertEqual(read(channel, 10)[:4], b"\x05\x00\x00\x01")
                        channel.sendall(b"numeric-relay\0\xff")
                        self.assertEqual(read(channel, 15), b"numeric-relay\0\xff")
                    self.assertEqual(proxy.seen, [(host, port)])


if __name__ == "__main__":
    unittest.main()
