"""Bounded synthetic USB/IP peripheral for real guest VHCI isochronous acceptance."""
import contextlib
import json
import socket
import struct
import threading


DEVICE = bytes.fromhex("12010002000000406b1d0901000100000001")
CONFIG = bytes.fromhex("0902290001010080320904000000ff0000000904000102ff0000000705810140000107050101400001")
DEVID = 0x70001


def exact(connection, length):
    value = bytearray()
    while len(value) < length:
        part = connection.recv(length - len(value))
        if not part:
            raise EOFError()
        value.extend(part)
    return bytes(value)


class Peer:
    def __init__(self, data, observer):
        self.data, self.observer = data, observer
        self.configuration = self.alternate = self.incoming = 0
        self.lock = threading.Lock()
        self.stop = threading.Event()
        self.errors, self.threads = [], []
        self.pending = {}
        self.counts = {"iso_in": 0, "iso_out": 0, "unlinks": 0, "layout_observations": 0}

    def __enter__(self):
        for operation in (self._data, self._observe):
            thread = threading.Thread(target=self._run, args=(operation,), daemon=True)
            self.threads.append(thread)
            thread.start()
        return self

    def _run(self, operation):
        try:
            operation()
        except (EOFError, BrokenPipeError, ConnectionResetError):
            pass
        except Exception as error:
            if not self.stop.is_set():
                self.errors.append(f"{type(error).__name__}: {error}")

    def _observe(self):
        while not self.stop.is_set():
            value = bytearray()
            while len(value) < 64:
                byte = exact(self.observer, 1)
                if byte == b"\n":
                    break
                value.extend(byte)
            request = json.loads(value)
            assert request in ({"op": "initial"}, {"op": "observe"}), "unknown observer operation"
            with self.lock:
                observed = {"configuration": self.configuration,
                            "alternates": [[0, self.alternate]] if self.configuration else [],
                            "endpoints": [{"address": endpoint, "interface": 0, "transfer_type": "isochronous"}
                                          for endpoint in (1, 129)] if self.configuration and self.alternate else []}
                if request["op"] == "initial":
                    result = {"devid": DEVID, "descriptors": list(DEVICE + CONFIG), "observed": observed}
                else:
                    result = observed
                    self.counts["layout_observations"] += 1
            self.observer.sendall(json.dumps(result, separators=(",", ":")).encode() + b"\n")

    def _data(self):
        for _ in range(512):
            header = exact(self.data, 48)
            command, sequence, devid, direction, endpoint, flags, length, start, packets, interval = struct.unpack(
                ">10I", header[:40])
            assert devid == DEVID and direction in (0, 1) and endpoint in (0, 1)
            if command == 2:
                target = flags
                assert target in self.pending, "unexpected synthetic ISO unlink"
                self.pending.pop(target)
                self.counts["unlinks"] += 1
                self.data.sendall(struct.pack(">12I", 4, sequence, 0, 0, 0, (-104) & 0xFFFFFFFF, 0, 0, 0, 0, 0, 0))
                continue
            assert command == 1 and length <= 65536 and packets <= 4, "unexpected synthetic USB request"
            payload = exact(self.data, length) if direction == 0 else b""
            iso = exact(self.data, packets * 16)
            if endpoint == 0:
                assert packets == 0
                response, status = self._control(header[40:48])
                self._reply(sequence, response if direction else b"", len(response) if direction else length, status)
            else:
                self._iso(sequence, direction, length, payload, iso)
        raise AssertionError("synthetic USB/IP request limit exceeded")

    def _control(self, setup):
        kind, request, value, index, length = struct.unpack("<BBHHH", setup)
        if kind == 0x80 and request == 6:
            return {1: DEVICE, 2: CONFIG}.get(value >> 8, b"")[:length], 0 if value >> 8 in (1, 2) else -32
        with self.lock:
            if kind == 0 and request == 9:
                assert value in (0, 1) and index == 0 and length == 0
                self.configuration, self.alternate = value, 0
            elif kind == 1 and request == 11:
                assert self.configuration == 1 and value in (0, 1) and index == 0 and length == 0
                self.alternate = value
            elif kind == 0x80 and request == 8:
                return bytes([self.configuration]), 0
            elif kind == 0x81 and request == 10:
                return bytes([self.alternate]), 0
            elif kind in (0x80, 0x81, 0x82) and request == 0:
                return b"\0\0"[:length], 0
            elif kind == 0x23 and request == 3 and value == 4:
                pass
            else:
                raise AssertionError(f"unexpected standard USB control {kind:02x}/{request:02x}")
        return b"", 0

    def _reply(self, sequence, payload, actual, status=0, descriptors=b"", errors=0):
        self.data.sendall(struct.pack(">12I", 3, sequence, 0, 0, 0, status & 0xFFFFFFFF, actual,
                                      0, len(descriptors) // 16, errors, 0, 0) + payload + descriptors)

    def _iso(self, sequence, direction, length, payload, iso):
        with self.lock:
            assert self.configuration == 1 and self.alternate == 1
        assert length == 256 and len(iso) == 64
        assert [struct.unpack(">4I", iso[offset:offset + 16])[:2] for offset in range(0, 64, 16)] == [
            (offset, 64) for offset in (0, 64, 128, 192)]
        if direction:
            self.incoming += 1
            self.counts["iso_in"] += 1
            if self.incoming == 3:
                self.pending[sequence] = True
                return
            lengths = [16, 0, 32, 64]
            statuses = [0, -18, 0, 0] if self.incoming == 2 else [0] * 4
            payload = b"".join(bytes([index + 1]) * size for index, size in enumerate(lengths))
        else:
            self.counts["iso_out"] += 1
            assert payload == bytes(range(256)), "guest ISO OUT bytes changed"
            payload, lengths, statuses = b"", [64] * 4, [0] * 4
        descriptors = b"".join(struct.pack(">4I", index * 64, 64, size, status & 0xFFFFFFFF)
                               for index, (size, status) in enumerate(zip(lengths, statuses)))
        self._reply(sequence, payload, sum(lengths), descriptors=descriptors, errors=sum(status != 0 for status in statuses))

    def __exit__(self, _kind, primary, _traceback):
        self.stop.set()
        for connection in (self.data, self.observer):
            with contextlib.suppress(OSError):
                connection.shutdown(socket.SHUT_RDWR)
            connection.close()
        for thread in self.threads:
            thread.join(timeout=2)
            if thread.is_alive():
                self.errors.append("synthetic USB peer thread did not stop")
        if self.errors:
            message = f"synthetic USB peer failed: {self.errors}"
            if primary is not None:
                primary.add_note(message)
            else:
                raise AssertionError(message)
