"""Non-root kernel class-node and usbfs operations against test-owned devices."""
import ctypes
import os
from pathlib import Path
import select


class Control(ctypes.Structure):
    _fields_ = [("type", ctypes.c_uint8), ("request", ctypes.c_uint8), ("value", ctypes.c_uint16),
                ("index", ctypes.c_uint16), ("length", ctypes.c_uint16), ("timeout", ctypes.c_uint32),
                ("data", ctypes.c_void_p)]


class Bulk(ctypes.Structure):
    _fields_ = [("endpoint", ctypes.c_uint32), ("length", ctypes.c_uint32),
                ("timeout", ctypes.c_uint32), ("data", ctypes.c_void_p)]


def ioctl(fd, number, argument):
    libc = ctypes.CDLL(None, use_errno=True)
    result = libc.ioctl(fd, number, ctypes.byref(argument))
    if result < 0:
        code = ctypes.get_errno()
        raise OSError(code, os.strerror(code))
    return result


def probe(request, device):
    assert os.geteuid() == 2000
    kind = request["kind"]
    nodes = device["nodes"]
    assert len(nodes) == 1, device
    if kind == "storage":
        descriptor = os.open(nodes[0], os.O_RDWR)
        try:
            original = os.pread(descriptor, 4096, 8192)
            assert len(original) == 4096
            payload = bytes(range(256)) * 16
            try:
                assert os.pwrite(descriptor, payload, 8192) == len(payload)
                os.fsync(descriptor)
                assert os.pread(descriptor, len(payload), 8192) == payload
            finally:
                os.pwrite(descriptor, original, 8192)
                os.fsync(descriptor)
            return {"storage_bytes": len(payload), "uid": os.geteuid()}
        finally:
            os.close(descriptor)
    raise AssertionError("unknown USB class probe")


def hid(descriptor, payload):
    assert os.geteuid() == 2000
    assert select.select([descriptor], [], [], 8)[0], "HID interrupt input timed out"
    assert os.read(descriptor, 8) == payload, "HID interrupt payload changed"
    assert os.write(descriptor, b"\x00" + payload) == 9
    return {"interrupt_bytes": len(payload), "uid": os.geteuid()}


def vendor(device):
    descriptor = os.open(device["raw"], os.O_RDWR)
    try:
        interface = next(Path(device["device"]).glob("*:*.0"))
        number = ctypes.c_uint(int((interface / "bInterfaceNumber").read_text(), 16))
        ioctl(descriptor, 0x8004550f, number)
        try:
            payload = b"Firemage vendor control\x00\xff"
            outgoing = ctypes.create_string_buffer(payload, len(payload))
            incoming = ctypes.create_string_buffer(len(payload))
            assert ioctl(descriptor, 0xc0185500, Control(0x40, 0x5b, 0, 0, len(payload), 5000, ctypes.addressof(outgoing))) == len(payload)
            assert ioctl(descriptor, 0xc0185500, Control(0xc0, 0x5c, 0, 0, len(payload), 5000, ctypes.addressof(incoming))) == len(payload)
            assert incoming.raw == payload
            endpoints = [(int((node / "bEndpointAddress").read_text(), 16), (node / "type").read_text().strip())
                         for node in interface.glob("ep_*")]
            outgoing_ep = next(address for address, kind in endpoints if kind == "Bulk" and not address & 128)
            incoming_ep = next(address for address, kind in endpoints if kind == "Bulk" and address & 128)
            payload = bytes(index % 63 for index in range(4096))
            outgoing = ctypes.create_string_buffer(payload, len(payload))
            incoming = ctypes.create_string_buffer(len(payload))
            assert ioctl(descriptor, 0xc0185502, Bulk(outgoing_ep, len(payload), 5000, ctypes.addressof(outgoing))) == len(payload)
            assert ioctl(descriptor, 0xc0185502, Bulk(incoming_ep, len(payload), 5000, ctypes.addressof(incoming))) == len(payload)
            assert incoming.raw == payload
            return {"control": True, "bulk_bytes": len(payload), "uid": os.geteuid()}
        finally:
            ioctl(descriptor, 0x80045510, number)
    finally:
        os.close(descriptor)
