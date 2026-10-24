"""Synthetic upstream for actual host VHCI/USBFS ISO transfer accounting."""
import struct
from .iso_peer import DEVID, Peer, exact


class IsoPeer(Peer):
    def __init__(self, data, observer):
        super().__init__(data, observer)
        self.mode = "guest"
        self.packet_index = 0
        self.chunks = []

    def select(self, mode):
        with self.lock:
            assert not self.pending, "cannot change ISO case with pending transfers"
            self.mode, self.packet_index, self.chunks = mode, 0, []
            self.incoming = 0

    def _data(self):
        for _ in range(4096):
            header = exact(self.data, 48)
            command, sequence, devid, direction, endpoint, flags, length, start, packets, interval = struct.unpack(
                ">10I", header[:40])
            assert devid == DEVID and direction in (0, 1) and endpoint in (0, 1)
            if command == 2:
                assert flags in self.pending, "unexpected emulated ISO unlink"
                self.pending.pop(flags)
                self.counts["unlinks"] += 1
                self.data.sendall(struct.pack(">12I", 4, sequence, 0, 0, 0, (-104) & 0xFFFFFFFF, 0, 0, 0, 0, 0, 0))
                continue
            assert command == 1 and length <= 65536 and packets <= 128
            payload = exact(self.data, length) if direction == 0 else b""
            iso = exact(self.data, packets * 16)
            if endpoint == 0:
                assert packets == 0
                response, status = self._control(header[40:48])
                self._reply(sequence, response if direction else b"", len(response) if direction else length, status)
            else:
                self.chunks.append({"packets": packets, "flags": flags, "start": start, "interval": interval})
                self._iso(sequence, direction, length, payload, iso)
        raise AssertionError("emulated host ISO request bound exceeded")

    def _iso(self, sequence, direction, length, payload, iso):
        if self.mode == "guest":
            return super()._iso(sequence, direction, length, payload, iso)
        with self.lock:
            assert self.configuration == self.alternate == 1
            mode = self.mode
        packets = [struct.unpack(">4I", iso[index:index + 16]) for index in range(0, len(iso), 16)]
        assert 0 < len(packets) <= 128 and length == len(packets) * 4
        assert [(packet[0], packet[1]) for packet in packets] == [(index * 4, 4) for index in range(len(packets))]
        self.counts["iso_in" if direction else "iso_out"] += 1
        if mode == "hold":
            self.pending[sequence] = True
            return
        statuses = [-18 if mode == "error" and index == 0 else 0 for index in range(len(packets))]
        lengths = [0 if status else 2 if direction else 4 for status in statuses]
        if not direction:
            expected = b"".join(bytes((index % 251 for index in range(number * 8, number * 8 + 4)))
                                for number in range(self.packet_index, self.packet_index + len(packets)))
            assert payload == expected, "ISO OUT gathering changed sparse guest bytes"
        self.packet_index += len(packets)
        descriptors = b"".join(struct.pack(">4I", index * 4, 4, actual, status & 0xFFFFFFFF)
                               for index, (actual, status) in enumerate(zip(lengths, statuses)))
        self._reply(sequence, b"x" * sum(lengths) if direction else b"", sum(lengths), descriptors=descriptors,
                    errors=sum(status != 0 for status in statuses))
