"""Exact-device USBFS driver operations for the disposable lifecycle proof."""
import array
import ctypes
import fcntl
import os
from pathlib import Path
import stat
import struct


def interfaces(device):
    rows = []
    for item in sorted(device.glob(device.name + ":*")):
        driver = item / "driver"
        rows.append({"number": int((item / "bInterfaceNumber").read_text(), 16),
                     "alternate": int((item / "bAlternateSetting").read_text()),
                     "driver": str(driver.resolve(strict=True)) if driver.exists() else None})
    return rows


def value(descriptor, operation, number):
    fcntl.ioctl(descriptor, operation, array.array("I", [number]))


def quiesce(descriptor, saved):
    claimed = []
    try:
        for item in saved:
            name = Path(item["driver"]).name.encode() if item["driver"] else b""
            assert len(name) <= 255 and item["number"] < 64
            payload = struct.pack("II256s", item["number"], 1, name)
            fcntl.ioctl(descriptor, 0x8108551b, payload)
            claimed.append(item["number"])
    finally:
        for number in claimed:
            value(descriptor, 0x80045510, number)


def configure(descriptor, configuration):
    value(descriptor, 0x80045505, configuration)


class DriverIoctl(ctypes.Structure):
    _fields_ = [("interface", ctypes.c_int), ("code", ctypes.c_int), ("data", ctypes.c_void_p)]


def reconnect(descriptor, device, saved):
    for expected in saved:
        current = next(row for row in interfaces(device) if row["number"] == expected["number"])
        if expected["driver"] and current["driver"] is None:
            request = DriverIoctl(expected["number"], 0x5517, None)
            result = ctypes.CDLL(None, use_errno=True).ioctl(descriptor, 0xc0105512, ctypes.byref(request))
            if result < 0:
                raise OSError(ctypes.get_errno(), "USBFS host driver reconnect failed")
    assert interfaces(device) == saved, (interfaces(device), saved)


def fresh_default(device, expected, identity):
    directory = os.open(device.resolve(strict=True), os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC)
    attribute = None
    try:
        attribute = os.open("authorized", os.O_RDWR | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=directory)
        info = os.fstat(attribute)
        assert stat.S_ISREG(info.st_mode) and info.st_uid == 0 and not info.st_mode & 0o022
        assert identity(device) == expected, "replacement changed before pinned host-only reprobe"
        assert os.read(attribute, 16).strip() == b"1", "replacement is disabled by host policy"
        os.lseek(attribute, 0, os.SEEK_SET)
        # This per-device file retains its kernel object; a reused bus ID cannot redirect either write.
        assert os.write(attribute, b"0") == 1
        os.lseek(attribute, 0, os.SEEK_SET)
        assert os.write(attribute, b"1") == 1
        assert identity(device) == expected, "replacement changed during host-only reprobe"
    finally:
        if attribute is not None:
            os.close(attribute)
        os.close(directory)
