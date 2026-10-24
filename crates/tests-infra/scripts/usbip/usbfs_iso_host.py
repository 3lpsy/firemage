"""One tracked host VHCI import; only an exact synthetic device reaches the adapter."""
import array
import contextlib
import fcntl
import os
from pathlib import Path
import socket
from types import SimpleNamespace

from .common import wait_for
from .iso_peer import CONFIG, DEVICE, DEVID
from .usbfs_iso_peer import IsoPeer
from .usbfs_host import identity, open_usb, CLAIM_PORT, RELEASE_PORT
from .usbfs_fd import configure


class IsoHost:
    def __init__(self, *, import_only=False):
        self.stack = contextlib.ExitStack()
        self.import_only = import_only
        self.root = self.port = self.device = self.key = None
        self.hub_fd = self.device_fd = None
        self.attached = False
        self.quiesced = True
        self.cleanup_errors = []

    def rows(self):
        rows = {}
        for path in sorted(self.root.glob("status*")):
            for line in path.read_text().splitlines()[1:]:
                values = line.split()
                if len(values) == 7 and values[0] in ("hs", "ss"):
                    rows[int(values[1])] = {"hub": values[0], "state": int(values[2]),
                        "devid": int(values[4], 16), "busid": values[6]}
        return rows

    def __enter__(self):
        try:
            lock = self.stack.enter_context(open("/run/firemage-usbfs-iso.lock", "a+b"))
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            self.root = Path("/sys/devices/platform/vhci_hcd.0").resolve(strict=True)
            assert self.root.name == "vhci_hcd.0" and self.root.stat().st_uid == 0
            self.port = next(port for port, row in self.rows().items() if row["hub"] == "hs" and row["state"] == 4)
            kernel, data = socket.socketpair()
            observe, unused = socket.socketpair()
            for item in (kernel, data, observe, unused):
                self.stack.enter_context(item)
            self.peer = self.stack.enter_context(IsoPeer(data, observe))
            (self.root / "attach").write_text(f"{self.port} {kernel.fileno()} {DEVID} 3")
            self.attached = True
            kernel.close()
            self.device = wait_for("exact synthetic host VHCI import", self.find_device)
            self.key = identity(self.device)
            assert (self.device / "descriptors").read_bytes() == DEVICE + CONFIG
            assert "vhci_hcd.0" in self.device.resolve().parts
            self.gadget = SimpleNamespace(devid=(int((self.device / "busnum").read_text()) << 16) |
                                          int((self.device / "devnum").read_text()))
            self.hub = self.device.resolve().parent
            self.hub_key = identity(self.hub)
            self.child_port = int(self.device.name.rsplit("-", 1)[1].rsplit(".", 1)[-1])
            if self.import_only:
                return self
            self.hub_fd = open_usb(self.hub, self.hub_key)
            fcntl.ioctl(self.hub_fd, CLAIM_PORT, array.array("I", [self.child_port]))
            assert not any((item / "driver").exists() for item in self.device.glob(self.device.name + ":*"))
            self.device_fd = open_usb(self.device, self.key)
            configure(self.device_fd, 0)
            assert identity(self.device) == self.key
            return self
        except BaseException as error:
            self.__exit__(type(error), error, error.__traceback__)
            raise

    def find_device(self):
        row = self.rows()[self.port]
        if row["state"] != 6 or row["devid"] != DEVID:
            return None
        device = Path("/sys/bus/usb/devices") / row["busid"]
        if not (device / "descriptors").exists():
            return None
        assert "vhci_hcd.0" in device.resolve().parts, "ISO import escaped the emulated controller"
        if not (device / "bConfigurationValue").exists() or (device / "bConfigurationValue").read_text().strip() != "1":
            return None
        return device

    def handed_off(self):
        os.close(self.device_fd)
        self.device_fd = None

    def disconnect_import(self):
        # Shutdown revokes only our import; Peer closes its socket after stopping the reader.
        with contextlib.suppress(OSError):
            self.peer.data.shutdown(socket.SHUT_RDWR)

        def completed():
            row = self.rows()[self.port]
            if row["state"] == 4:
                return "free"
            if row["state"] == 6:
                if row["devid"] != DEVID:
                    return "changed"
                if self.key is not None:
                    current = Path("/sys/bus/usb/devices") / row["busid"]
                    if identity(current) != self.key:
                        return "changed"
            return None

        outcome = wait_for("owned host VHCI session revoked", completed)
        assert outcome == "free", "host VHCI port acquired a different occupant; it was left untouched"

    def __exit__(self, kind, primary, traceback):
        if not self.quiesced:
            error = "cannot release host ISO ownership while adapter descendants remain"
            self.cleanup_errors.append(error)
            if primary:
                primary.add_note(error)
                return
            raise AssertionError(error)
        try:
            if self.device_fd is not None:
                os.close(self.device_fd)
                self.device_fd = None
            if self.hub_fd is not None:
                descriptor, self.hub_fd = self.hub_fd, None
                try:
                    fcntl.ioctl(descriptor, RELEASE_PORT, array.array("I", [self.child_port]))
                finally:
                    os.close(descriptor)
            if self.attached:
                self.disconnect_import()
                self.attached = False
        except Exception as error:
            self.cleanup_errors.append(str(error))
        finally:
            try:
                self.stack.__exit__(kind, primary, traceback)
            except Exception as error:
                self.cleanup_errors.append(str(error))
        if self.cleanup_errors:
            if primary:
                primary.add_note(f"host ISO cleanup: {self.cleanup_errors}")
            else:
                raise AssertionError(self.cleanup_errors)
