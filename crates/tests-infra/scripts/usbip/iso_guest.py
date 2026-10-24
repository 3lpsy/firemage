"""Actual guest usbfs ISO URBs; the production helper owns the real VHCI attachment."""
import ctypes
import contextlib
import errno
import os
from pathlib import Path
import time


class Urb(ctypes.Structure):
    _fields_ = [("type", ctypes.c_ubyte), ("endpoint", ctypes.c_ubyte), ("status", ctypes.c_int),
                ("flags", ctypes.c_uint), ("buffer", ctypes.c_void_p), ("buffer_length", ctypes.c_int),
                ("actual_length", ctypes.c_int), ("start_frame", ctypes.c_int), ("number_of_packets", ctypes.c_int),
                ("error_count", ctypes.c_int), ("signr", ctypes.c_uint), ("usercontext", ctypes.c_void_p)]


class Packet(ctypes.Structure):
    _fields_ = [("length", ctypes.c_uint), ("actual_length", ctypes.c_uint), ("status", ctypes.c_int)]


class IsoUrb(Urb):
    _fields_ = [("packets", Packet * 4)]


LIBC = ctypes.CDLL(None, use_errno=True)
LIBC.ioctl.argtypes = (ctypes.c_int, ctypes.c_ulong, ctypes.c_void_p)
LIBC.ioctl.restype = ctypes.c_int


def ioctl(descriptor, direction, number, size, value):
    command = (direction << 30) | (size << 16) | (ord("U") << 8) | number
    if LIBC.ioctl(descriptor, command, ctypes.byref(value)) < 0:
        code = ctypes.get_errno()
        raise OSError(code, os.strerror(code))


def device():
    matches = []
    for path in Path("/sys/bus/usb/devices").iterdir():
        if (path / "idProduct").exists() and (path / "idVendor").read_text().strip() == "1d6b" and (
                path / "idProduct").read_text().strip() == "0109":
            matches.append(path)
    assert len(matches) == 1, "synthetic ISO device unavailable or ambiguous"
    path = matches[0]
    return Path(f'/dev/bus/usb/{int((path / "busnum").read_text()):03}/{int((path / "devnum").read_text()):03}')


def is_present():
    for path in Path("/sys/bus/usb/devices").iterdir():
        with contextlib.suppress(FileNotFoundError):
            if ((path / "idVendor").read_text().strip() == "1d6b" and
                    (path / "idProduct").read_text().strip() == "0109" and
                    (path / "bConfigurationValue").read_text().strip() == "1" and
                    (path / f"{path.name}:1.0").is_dir()):
                return True
    return False


def submit(descriptor, incoming):
    buffer = ctypes.create_string_buffer(bytes(range(256)), 256)
    urb = IsoUrb(type=0, endpoint=0x81 if incoming else 1, flags=2, buffer=ctypes.addressof(buffer),
                 buffer_length=256, number_of_packets=4)
    for packet in urb.packets:
        packet.length = 64
    ioctl(descriptor, 2, 10, ctypes.sizeof(Urb), urb)
    return urb, buffer


def reap(descriptor, urb):
    deadline = time.monotonic() + 5
    address = ctypes.c_void_p()
    while True:
        try:
            ioctl(descriptor, 1, 13, ctypes.sizeof(address), address)
            assert address.value == ctypes.addressof(urb), "unexpected ISO completion identity"
            return
        except OSError as error:
            if error.errno != errno.EAGAIN or time.monotonic() >= deadline:
                raise
            time.sleep(0.01)


def verify():
    assert ctypes.sizeof(Urb) == 56 and IsoUrb.packets.offset == 56, "unexpected x86_64 usbfs ABI"
    descriptor = os.open(device(), os.O_RDWR | os.O_NONBLOCK)
    try:
        ioctl(descriptor, 2, 15, 4, ctypes.c_uint(0))
        ioctl(descriptor, 2, 4, 8, (ctypes.c_uint * 2)(0, 1))
        urb, buffer = submit(descriptor, True)
        reap(descriptor, urb)
        lengths = [packet.actual_length for packet in urb.packets]
        assert urb.status == 0 and lengths == [16, 0, 32, 64], (urb.status, lengths)
        for index, length in enumerate(lengths):
            assert buffer.raw[index * 64:index * 64 + length] == bytes([index + 1]) * length
        outgoing, sent = submit(descriptor, False)
        reap(descriptor, outgoing)
        assert outgoing.status == 0 and outgoing.actual_length == 256, outgoing.status
        failed, received = submit(descriptor, True)
        reap(descriptor, failed)
        assert failed.error_count == 1 and [packet.status for packet in failed.packets] == [0, -18, 0, 0]
        held, retained = submit(descriptor, True)
        time.sleep(0.1)
        ioctl(descriptor, 0, 11, 0, held)
        reap(descriptor, held)
        assert held.status < 0, "pending ISO transfer was not cancelled"
        return {"in_bytes": sum(lengths), "out_bytes": outgoing.actual_length, "packet_errors": failed.error_count,
                "cancelled": True, "real_usbfs_vhci": True}
    finally:
        os.close(descriptor)
