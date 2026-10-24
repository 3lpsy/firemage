"""Real host USBFS ISO, including split wire requests and the full guest VHCI path."""
import socket
import struct

from . import control
from .common import request, wait_for
from .iso_peer import exact
from .usbfs_iso_host import IsoHost
from .usbfs_iso_process import Pipeline


def frame(sequence, devid, incoming, endpoint, length, packets=0, flags=0, setup=bytes(8)):
    return struct.pack(">10I", 1, sequence, devid, int(incoming), endpoint, flags, length, 70, packets, 1) + setup


def response(connection, incoming):
    values = struct.unpack(">12I", exact(connection, 48))
    assert values[0] == 3 and values[2:5] == (0, 0, 0), values
    assert values[6] <= 4 * 1024 * 1024 and values[8] <= 1024
    payload = exact(connection, values[6]) if incoming else b""
    packets = exact(connection, values[8] * 16)
    return values, payload, [struct.unpack(">4I", packets[index:index + 16]) for index in range(0, len(packets), 16)]


def direct(arguments, results, report):
    with IsoHost() as host:
        first, guest = socket.socketpair()
        with first, guest, Pipeline(arguments, results, host, first, "split"):
            guest.settimeout(10)
            for sequence, kind, command in ((1, 0, 9), (2, 1, 11)):
                guest.sendall(frame(sequence, host.gadget.devid, False, 0, 0,
                                    setup=struct.pack("<BBHHH", kind, command, 1, 0, 0)))
                assert response(guest, False)[0][5] == 0
            packets = b"".join(struct.pack(">4I", index * 8, 4, 0, 0) for index in range(257))
            for sequence, mode, incoming in ((3, "in", True), (4, "out", False), (5, "error", True)):
                host.peer.select(mode)
                payload = b"" if incoming else bytes(index % 251 for index in range(257 * 8))
                guest.sendall(frame(sequence, host.gadget.devid, incoming, 1, 257 * 8, 257) + payload + packets)
                header, data, completed = response(guest, incoming)
                assert header[1] == sequence and header[5] == 0 and header[7] == 70, header
                assert [(item[0], item[1]) for item in completed] == [(index * 8, 4) for index in range(257)]
                errors = 3 if mode == "error" else 0
                expected = (257 - errors) * 2 if incoming else 257 * 4
                assert (header[6], header[8], header[9]) == (expected, 257, errors), header
                assert sum(item[2] for item in completed) == expected
                assert sum(item[3] != 0 for item in completed) == errors
                assert data == (b"x" * expected if incoming else b"")
                assert [item["packets"] for item in host.peer.chunks] == [128, 128, 1], host.peer.chunks
                assert [item["start"] for item in host.peer.chunks] == [70, 198, 326], host.peer.chunks
                assert all(item["flags"] & 2 == 0 and item["interval"] == 1 for item in host.peer.chunks)
            host.peer.select("hold")
            guest.sendall(frame(6, host.gadget.devid, True, 1, 257 * 8, 257, 2) + packets)
            wait_for("three real USBFS ISO children pending", lambda: len(host.peer.pending) == 3)
            before = host.peer.counts["unlinks"]
            guest.sendall(struct.pack(">12I", 2, 7, host.gadget.devid, 0, 0, 6, 0, 0, 0, 0, 0, 0))
            cancelled = struct.unpack(">12I", exact(guest, 48))
            assert cancelled[0:2] == (4, 7) and cancelled[5] == (-104) & 0xFFFFFFFF, cancelled
            assert not host.peer.pending and host.peer.counts["unlinks"] - before == 3
            assert all(item["flags"] & 2 for item in host.peer.chunks)
            report["usbfs_iso_split"] = {"packets": 257, "child_packets": [128, 128, 1],
                "compact_input": True, "sparse_output": True, "packet_errors": 3, "cancelled_children": 3,
                "real_host_usbfs": True, "requested_frames": [70, 198, 326], "actual_hcd_frames": "unavailable"}
    print("PASS USBFS ISO: real host VHCI/usbfs, 257 packets split 128/128/1, sparse OUT, compact IN, errors and group unlink", flush=True)


def full_guest(arguments, results, guest, report):
    assert not request(guest.vsock, {"op": "iso-status"})["present"]
    with IsoHost() as host:
        hello = control.prepare(guest.vsock, host.gadget.devid, 3)
        primary = None
        try:
            with control.handoff(guest.vsock, hello) as data:
                control.attached(guest.vsock, hello)
                with Pipeline(arguments, results, host, data, "guest"):
                    wait_for("nested real guest ISO enumeration", lambda: request(guest.vsock, {"op": "iso-status"})["present"], 30)
                    transfer = request(guest.vsock, {"op": "iso-exchange"})
                    assert transfer == {"in_bytes": 112, "out_bytes": 256, "packet_errors": 1,
                                        "cancelled": True, "real_usbfs_vhci": True}, transfer
                    assert host.peer.counts["iso_in"] == 3 and host.peer.counts["iso_out"] == 1
                    assert host.peer.counts["unlinks"] == 1 and not host.peer.pending
                    control.detach(guest.vsock, hello)
                    wait_for("nested guest ISO detach", lambda: not request(guest.vsock, {"op": "iso-status"})["present"])
                    report["usbfs_iso_guest"] = {"production_guest_helper": True, "production_validator": True,
                        "real_host_usbfs": True, "transfer": transfer, "physical_timing": "not tested"}
        except BaseException as error:
            primary = error
            raise
        finally:
            try:
                control.detach(guest.vsock, hello)
            except Exception as error:
                if primary:
                    primary.add_note(f"nested guest ISO detach: {error}")
                else:
                    raise
    print("PASS USBFS ISO guest: host VHCI -> actual USBFS -> confined adapter/validator -> guest VHCI, packet errors and unlink", flush=True)


def verify(arguments, results, guest, report):
    direct(arguments, results, report)
    full_guest(arguments, results, guest, report)
