"""One test-owned CDC ACM gadget; never take over an existing physical device."""
import contextlib
import errno
import os
from pathlib import Path
import select
import termios
import threading
import time
import tty
import uuid

from .common import wait_for


class Gadget:
    def __init__(self, serial=None, configurations=1):
        assert configurations in (1, 2)
        self.configurations = configurations
        self.serial = serial or "fm-proof-" + uuid.uuid4().hex
        self.controller = None
        self.root = Path("/sys/kernel/config/usb_gadget") / ("fm-proof-" + uuid.uuid4().hex)
        self.device = None
        self.stop = threading.Event()
        self.echo = None
        self.echo_ready = threading.Event()
        self.descriptor = None
        self.serial_path = None
        self.echo_read = self.echo_written = self.echo_opens = 0
        self.error = None
        self.original_driver = None
        self.cleanup_errors = []

    def __enter__(self):
        try:
            self.root.mkdir()
            for name, value in {"idVendor": "0x1d6b", "idProduct": "0x0104", "bcdDevice": "0x0100",
                                "bcdUSB": "0x0200"}.items():
                (self.root / name).write_text(value)
            strings = self.root / "strings/0x409"
            strings.mkdir()
            for name, value in {"serialnumber": self.serial, "manufacturer": "Firemage test",
                                "product": "USB/IP serial proof"}.items():
                (strings / name).write_text(value)
            function = self.root / "functions/acm.proof"
            function.mkdir()
            if (function / "console").exists():
                (function / "console").write_text("0")
            for number in range(1, self.configurations + 1):
                config = self.root / f"configs/c.{number}"
                config.mkdir()
                (config / "MaxPower").write_text("100")
                (config / "acm.proof").symlink_to(function)
            used = {p.read_text().strip() for p in self.root.parent.glob("*/UDC") if p.parent != self.root}
            controllers = [p.name for p in Path("/sys/class/udc").glob("dummy_udc.*") if p.name not in used]
            assert controllers, "no unused dummy_hcd controller; refusing to use a physical controller"
            self.controller = controllers[0]
            (self.root / "UDC").write_text(self.controller)
            self.device = wait_for("test gadget enumeration", self._find)
            self.busid = self.device.name
            self.original_driver = (self.device / "driver").resolve(strict=True)
            assert self.original_driver.name == "usb", self.original_driver
            assert self.device.resolve().is_relative_to(Path("/sys/devices/platform"))
            assert "dummy_hcd" in str(self.device.resolve()), self.device
            self.devid = (int((self.device / "busnum").read_text()) << 16) | int((self.device / "devnum").read_text())
            self.speed = {"1.5": 1, "12": 2, "480": 3, "5000": 5, "10000": 6, "20000": 6}[(self.device / "speed").read_text().strip()]
            port = int((function / "port_num").read_text())
            path = wait_for("gadget serial node", lambda: (p if (p := Path(f"/dev/ttyGS{port}")).exists() else None))
            self.serial_path = path
            self.start_echo()
            return self
        except BaseException as error:
            self.__exit__(type(error), error, error.__traceback__)
            raise

    def _find(self):
        for device in Path("/sys/bus/usb/devices").iterdir():
            with contextlib.suppress(FileNotFoundError):
                if (device / "serial").read_text().strip() == self.serial:
                    controller = "dummy_hcd." + self.controller.rsplit(".", 1)[1]
                    if controller in device.resolve().parts:
                        return device
        return None

    def start_echo(self):
        assert not self.error, self.error
        if self.echo is None:
            self.stop.clear()
            self.echo = threading.Thread(target=self._echo, daemon=True)
            self.echo.start()
        wait_for("gadget serial echo", self.echo_ready.is_set)

    def stop_echo(self):
        self.stop.set()
        if self.echo:
            self.echo.join(timeout=2)
            assert not self.echo.is_alive(), "gadget echo thread did not stop"
            self.echo = None
        assert self.descriptor is None, "gadget echo retained its serial descriptor"

    def _echo(self):
        try:
            while not self.stop.is_set():
                try:
                    if self.descriptor is None:
                        self.descriptor = os.open(self.serial_path, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
                        self.echo_opens += 1
                        tty.setraw(self.descriptor, when=termios.TCSANOW)
                        self.echo_ready.set()
                    ready, _, _ = select.select([self.descriptor], [], [], 0.2)
                    if ready:
                        value = os.read(self.descriptor, 65536)
                        if not value:
                            raise OSError(errno.EIO, "gadget serial hung up")
                        self.echo_read += len(value)
                        offset = 0
                        while offset < len(value) and not self.stop.is_set():
                            _, writable, _ = select.select([], [self.descriptor], [], 0.2)
                            if writable:
                                try:
                                    count = os.write(self.descriptor, value[offset:])
                                except BlockingIOError:
                                    continue
                                if count == 0:
                                    raise OSError(errno.EIO, "gadget serial write closed")
                                offset += count
                                self.echo_written += count
                except (OSError, termios.error) as error:
                    code = getattr(error, "errno", error.args[0])
                    if code == errno.EAGAIN:
                        continue
                    if code not in (errno.EIO, errno.ENODEV, errno.ENXIO, errno.ENOENT):
                        raise
                    # Whole-device unbind hangs up existing ttyGS descriptors permanently.
                    # Reopen after each configuration change instead of spinning on EOF.
                    self.echo_ready.clear()
                    if self.descriptor is not None:
                        os.close(self.descriptor)
                        self.descriptor = None
                    self.stop.wait(0.05)
        except BaseException as error:
            self.error = str(error)
        finally:
            self.echo_ready.clear()
            if self.descriptor is not None:
                os.close(self.descriptor)
                self.descriptor = None

    def verify_restored(self):
        """Confirm restoration; the USBFS transport owner performs all host mutations."""
        self.stop_echo()
        if self.device is None or self._find() != self.device:
            return False
        current = self.device / "driver"
        assert current.exists() and current.resolve() == self.original_driver, "host USB driver was not restored"
        wait_for("host CDC ACM restoration", lambda: list(self.device.glob("*/tty/ttyACM*")))
        return True

    def host_exchange(self):
        # A tty node can appear before the emulated peripheral reopens after hangup.
        # Install its fresh reader before the host sends the recovery payload.
        self.start_echo()
        nodes = wait_for("host CDC ACM serial node", lambda: list(self.device.glob("*/tty/ttyACM*")))
        assert len(nodes) == 1, nodes
        path = Path("/dev") / nodes[0].name
        wait_for("restored host serial node", path.exists)
        descriptor = os.open(path, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
        try:
            tty.setraw(descriptor, when=termios.TCSANOW)
            payload = b"restored-host-device\x00\xff" * 128
            received, sent = bytearray(), 0
            deadline = time.monotonic() + 10
            while len(received) < len(payload) and time.monotonic() < deadline:
                readable, writable, _ = select.select(
                    [descriptor], [descriptor] if sent < len(payload) else [], [], 0.1)
                if writable:
                    sent += os.write(descriptor, payload[sent:])
                if readable:
                    received.extend(os.read(descriptor, 65536))
            assert received == payload, (sent, len(received))
            return len(received)
        finally:
            os.close(descriptor)

    def __exit__(self, _kind, primary, _traceback):
        errors = []
        try:
            self.verify_restored()
        except Exception as error:
            errors.append(f"restore: {error}")
        try:
            self.stop_echo()
        except AssertionError as error:
            errors.append(str(error))
        if self.root.exists():
            for operation in (
                lambda: (self.root / "UDC").write_text("\n"),
                *[lambda number=number: (self.root / f"configs/c.{number}/acm.proof").unlink(missing_ok=True)
                  for number in range(1, self.configurations + 1)],
                lambda: (self.root / "functions/acm.proof").rmdir(),
                *[lambda number=number: (self.root / f"configs/c.{number}").rmdir()
                  for number in range(1, self.configurations + 1)],
                lambda: (self.root / "strings/0x409").rmdir(),
                self.root.rmdir,
            ):
                try:
                    operation()
                except OSError as error:
                    errors.append(str(error))
        self.cleanup_errors = errors
        if errors:
            if primary is not None:
                primary.add_note(f"USB/IP gadget cleanup failed: {errors}")
            else:
                raise AssertionError(f"USB/IP gadget cleanup failed: {errors}")
