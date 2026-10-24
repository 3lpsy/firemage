"""Test-owned USBFS port claims; no kernel USB/IP match table is involved."""
import array
import fcntl
import hashlib
import os
from pathlib import Path
import stat

from . import usbfs_fd

CLAIM_PORT = 0x80045518
RELEASE_PORT = 0x80045519


def identity(path):
    resolved = path.resolve(strict=True)
    info = resolved.stat()
    assert info.st_uid == 0 and not info.st_mode & 0o022, "untrusted USB sysfs directory"
    return (str(resolved), info.st_dev, info.st_ino, (path / "busnum").read_text().strip(),
            (path / "devnum").read_text().strip(), hashlib.sha256((path / "descriptors").read_bytes()).hexdigest())


def open_usb(path, expected):
    assert identity(path) == expected, "USB observation changed before opening usbfs"
    bus, number = int(expected[3]), int(expected[4])
    node = Path(f"/dev/bus/usb/{bus:03}/{number:03}")
    major, minor = map(int, (path / "dev").read_text().split(":"))
    assert major == 189, "unexpected USB character major"
    descriptor = os.open(node, os.O_RDWR | os.O_CLOEXEC | os.O_NOFOLLOW)
    try:
        info = os.fstat(descriptor)
        assert stat.S_ISCHR(info.st_mode) and info.st_uid == 0 and info.st_rdev == os.makedev(major, minor)
        assert identity(path) == expected, "USB observation changed while opening usbfs"
        return descriptor
    except BaseException:
        os.close(descriptor)
        raise



class Claim:
    def __init__(self, gadget):
        self.gadget = gadget
        self.device = gadget.device
        self.key = identity(self.device)
        self.hub_fd = self.device_fd = None
        self.unbound = False
        self.port = int(self.device.name.split("-", 1)[1].rsplit(".", 1)[-1])
        self.hub = self.device.resolve(strict=True).parent
        self.hub_key = identity(self.hub)
        self.original = (self.device / "driver").resolve(strict=True)
        assert self.original == Path("/sys/bus/usb/drivers/usb").resolve()
        assert any(part.startswith("dummy_hcd.") for part in self.device.resolve().parts), "proof refuses physical hardware"
        self.configuration = int((self.device / "bConfigurationValue").read_text().strip() or "0")
        self.interfaces = usbfs_fd.interfaces(self.device)

    def takeover(self):
        self.gadget.stop_echo()
        self.hub_fd = open_usb(self.hub, self.hub_key)
        fcntl.ioctl(self.hub_fd, CLAIM_PORT, array.array("I", [self.port]))
        self.device_fd = open_usb(self.device, self.key)
        assert usbfs_fd.interfaces(self.device) == self.interfaces
        usbfs_fd.quiesce(self.device_fd, self.interfaces)
        usbfs_fd.configure(self.device_fd, 0)
        self.unbound = True
        assert (self.device / "driver").resolve(strict=True) == self.original
        assert int((self.device / "bConfigurationValue").read_text().strip() or "0") == 0
        return self.device_fd

    def handed_off(self):
        assert self.device_fd is not None
        os.close(self.device_fd)
        self.device_fd = None

    def release_port(self):
        if self.hub_fd is not None:
            descriptor, self.hub_fd = self.hub_fd, None
            try:
                if identity(self.hub) == self.hub_key:
                    fcntl.ioctl(descriptor, RELEASE_PORT, array.array("I", [self.port]))
            finally:
                os.close(descriptor)

    def restore(self):
        if self.device_fd is not None:
            os.close(self.device_fd)
            self.device_fd = None
        try:
            same = identity(self.device) == self.key
        except FileNotFoundError:
            same = False
        if not same:
            self.release_port()
            return False
        assert (self.device / "driver").resolve(strict=True) == self.original
        configured = int((self.device / "bConfigurationValue").read_text().strip() or "0")
        if configured != self.configuration or usbfs_fd.interfaces(self.device) != self.interfaces:
            if self.hub_fd is None:
                self.hub_fd = open_usb(self.hub, self.hub_key)
                fcntl.ioctl(self.hub_fd, CLAIM_PORT, array.array("I", [self.port]))
            descriptor = open_usb(self.device, self.key)
            try:
                current = usbfs_fd.interfaces(self.device)
                expected = {item["number"]: item["driver"] for item in self.interfaces}
                assert all(item["driver"] is None or item["driver"] == expected.get(item["number"]) for item in current)
                usbfs_fd.quiesce(descriptor, current)
                usbfs_fd.configure(descriptor, self.configuration)
                self.release_port()
                usbfs_fd.reconnect(descriptor, self.device, self.interfaces)
            finally:
                os.close(descriptor)
        self.release_port()
        assert identity(self.device) == self.key
        assert int((self.device / "bConfigurationValue").read_text()) == self.configuration
        assert usbfs_fd.interfaces(self.device) == self.interfaces
        self.unbound = False
        return True

    def restore_replacement(self):
        # This is a fresh host-only repair, never reuse the previous key/configuration or guest grant.
        self.release_port()
        current = self.gadget._find()
        assert current is not None and identity(current) != self.key, "replacement must be a new connection"
        replacement = identity(current)
        assert current.resolve().parent == self.hub.resolve(), "replacement left the owned test port"
        assert (current / "driver").resolve(strict=True) == self.original
        usbfs_fd.fresh_default(current, replacement, identity)
        assert int((current / "bConfigurationValue").read_text().strip()) > 0
        self.gadget.device = current
        self.gadget.busid = current.name
        self.gadget.original_driver = self.original
        return replacement
