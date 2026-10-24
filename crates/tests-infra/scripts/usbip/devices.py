"""Additional test-owned USB classes; the managed runtime performs attachment."""
import contextlib
from pathlib import Path
import shutil
import tempfile
import uuid

from .common import wait_for
from .device_functions import FUNCTIONS, configure, node
from .usbfs_fd import interfaces


class Device:
    def __init__(self, kind):
        assert kind in FUNCTIONS, "unsupported test fixture kind"
        self.kind = kind
        self.serial = "fm-proof-" + uuid.uuid4().hex
        self.vendor = 0x1D6B
        self.product = {"hid": 0x105, "storage": 0x106, "vendor": 0x107, "ecm": 0x108}[kind]
        self.root = Path("/sys/kernel/config/usb_gadget") / self.serial
        self.device = self.function = self.original_driver = self.identity = None
        self.temporary = None
        self.userspace = None
        self.bound = False
        self.cleanup_errors = []

    def __enter__(self):
        try:
            self.temporary = Path(tempfile.mkdtemp(prefix="fm-usb-device-", dir="/var/lib"))
            self.directory = self.temporary
            self.root.mkdir()
            for name, value in {"idVendor": hex(self.vendor), "idProduct": hex(self.product),
                                "bcdDevice": "0x0100", "bcdUSB": "0x0200"}.items():
                (self.root / name).write_text(value)
            strings = self.root / "strings/0x409"
            strings.mkdir()
            for name, value in {"serialnumber": self.serial, "manufacturer": "Firemage test",
                                "product": "USB " + self.kind + " fixture"}.items():
                (strings / name).write_text(value)
            config = self.root / "configs/c.1"
            config.mkdir()
            (config / "MaxPower").write_text("100")
            self.function = configure(self)
            (config / self.function.name).symlink_to(self.function)
            used = {p.read_text().strip() for p in self.root.parent.glob("*/UDC") if p.parent != self.root}
            controllers = [p.name for p in Path("/sys/class/udc").glob("dummy_udc.*") if p.name not in used]
            assert controllers, "no unused dummy controller; refusing physical USB controller"
            self.controller = controllers[0]
            (self.root / "UDC").write_text(self.controller)
            self.device = wait_for("test gadget enumeration", self._find)
            path = self.device.resolve(strict=True)
            assert path.is_relative_to(Path("/sys/devices/platform")), path
            assert any(part.startswith("dummy_hcd.") for part in path.parts), path
            self.identity = (path, self.device.stat().st_ino)
            self.busid = self.device.name
            self.original_driver = (self.device / "driver").resolve(strict=True)
            assert self.original_driver.name == "usb", self.original_driver
            self.devid = (int((self.device / "busnum").read_text()) << 16) | int((self.device / "devnum").read_text())
            self.speed = {"1.5": 1, "12": 2, "480": 3, "5000": 5, "10000": 6, "20000": 6}[(self.device / "speed").read_text().strip()]
            node(self)
            self.original_configuration = int((self.device / "bConfigurationValue").read_text())
            self.original_interfaces = interfaces(self.device)
            return self
        except BaseException as error:
            self.__exit__(type(error), error, error.__traceback__)
            raise

    def _find(self):
        matches = []
        for device in Path("/sys/bus/usb/devices").iterdir():
            with contextlib.suppress(FileNotFoundError):
                if (device / "serial").read_text().strip() == self.serial:
                    matches.append(device)
        assert len(matches) <= 1, "ambiguous fixture serial"
        return matches[0] if matches else None

    def ensure_current(self):
        assert self._find() == self.device and self.identity == (
            self.device.resolve(strict=True), self.device.stat().st_ino), "fixture device changed"

    def _withdraw(self):
        if self.device is None:
            return
        self.ensure_current()
        current = self.device / "driver"
        assert current.resolve(strict=True) == self.original_driver, "original USB device driver was not restored"
        assert int((self.device / "bConfigurationValue").read_text()) == self.original_configuration
        assert interfaces(self.device) == self.original_interfaces, "original USB interface drivers were not restored"

    def __exit__(self, _kind, primary, _traceback):
        try:
            self._withdraw()
        except Exception as error:
            self.cleanup_errors.append(str(error))
        if self.userspace:
            try:
                self.userspace.stop()
            except Exception as error:
                self.cleanup_errors.append(str(error))
        if self.root.exists() and (self.userspace is None or self.userspace.process is None):
            operations = [lambda: (self.root / "UDC").write_text("\n")
                          if (self.root / "UDC").read_text().strip() else None]
            if self.userspace:
                operations.append(self.userspace.close)
            if self.function:
                operations.extend([
                    lambda: (self.root / "configs/c.1" / self.function.name).unlink(missing_ok=True),
                    self.function.rmdir,
                ])
            operations.extend([
                lambda: (self.root / "configs/c.1").rmdir(),
                lambda: (self.root / "strings/0x409").rmdir(),
                self.root.rmdir,
            ])
            for operation in operations:
                try:
                    operation()
                except Exception as error:
                    self.cleanup_errors.append(str(error))
        if self.temporary:
            # Never walk endpoint files if a failed teardown left FunctionFS mounted.
            if (self.directory / "functionfs").is_mount() or self.userspace and self.userspace.mounted:
                self.cleanup_errors.append("FunctionFS mount retained; temporary directory preserved")
            else:
                try:
                    shutil.rmtree(self.temporary)
                except OSError as error:
                    self.cleanup_errors.append(str(error))
        if self.cleanup_errors:
            message = f"USB gadget cleanup failed: {self.cleanup_errors}"
            if primary is not None:
                primary.add_note(message)
            else:
                raise AssertionError(message)
