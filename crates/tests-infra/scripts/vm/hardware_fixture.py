"""Test-owned host daemons, pinned clients and guest disk for Hardware acceptance."""
import contextlib
import json
import os
from pathlib import Path
import shutil
import socket
import socketserver
import signal
import threading
import subprocess
import tempfile

from .harness import wait_for
from .hardware_clients import command, unpack
from .hardware_coredevice import CoreDevice
from .hardware_usbmux import Fixture as Usb
from .service_maps_fixture import guest_disk

ADAPTERS = ["02:00:00:00:10:01", "02:00:00:00:10:02"]
ADDRESSES = ["AA:BB:CC:DD:EE:01", "AA:BB:CC:DD:EE:02"]


class EchoHandler(socketserver.BaseRequestHandler):
    def handle(self):
        with contextlib.suppress(OSError):
            while payload := self.request.recv(65536):
                self.request.sendall(payload)


class Echo(socketserver.ThreadingTCPServer):
    address_family = socket.AF_INET6
    daemon_threads = True
    block_on_close = False

    def server_bind(self):
        self.socket.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 0)
        super().server_bind()


class Fixture:
    def __init__(self, harness):
        self.harness = harness
        self.temporary = tempfile.TemporaryDirectory(prefix="fm-hardware-", dir="/var/lib")
        self.directory = Path(self.temporary.name)
        self.directory.chmod(0o755)
        self.processes, self.logs = [], []
        self.guests = []
        self.usb = self.core = None
        self.denied_listener = None
        self.previous = harness.env.get("FIREMAGE_HARDWARE")

    def __enter__(self):
        try:
            self.clients, self.manifest = unpack(self.harness.directory)
            shutil.copyfile(self.clients / "manifest.json", self.harness.results / "hardware-client-manifest.json")
            self.disk = self._disk()
            self.core = CoreDevice()
            self.denied_listener = Echo(("::", 0), EchoHandler)
            self.echo_thread = threading.Thread(target=self.denied_listener.serve_forever, daemon=True)
            self.echo_thread.start()
            self.denied_port = self.denied_listener.server_address[1]
            self.usb = Usb(self.directory, self.harness.uid_base, self.core)
            bus = self.directory / "bus.sock"
            config = self.directory / "bus.conf"
            config.write_text(f'<busconfig><type>session</type><listen>unix:path={bus}</listen>'
                              '<auth>EXTERNAL</auth><policy context="default"><allow user="*"/>'
                              '<allow own="*"/><allow send_destination="*"/>'
                              '<allow receive_sender="*"/></policy></busconfig>')
            self._spawn("dbus", bus_command(self.directory, config, self.harness.uid_base))
            wait_for("private Hardware fixture bus", bus.exists, 10)
            os.chown(bus, -1, self.harness.uid_base)
            bus.chmod(0o660)
            self.control_path = self.directory / "control.sock"
            self._spawn("bluez", command(self.clients, "firemage-test-bluez") +
                        ["--bus-address", "unix:path=" + str(bus), "--control", str(self.control_path)])
            wait_for("fake BlueZ control socket", self.control_path.exists, 10)
            assert not any(self.control({"op": "status"})["visible"]), "BlueZ fixture must start empty"
            # Peers and adapters are discovered: root-owned sockets and the fake BlueZ's two adapters.
            config = {"uid": self.harness.uid_base, "gid": self.harness.uid_base,
                      "usbmuxd": {"socket": str(self.usb.path)}, "bluetooth": {"socket": str(bus)}}
            self.harness.stop_server()
            self.harness.env["FIREMAGE_HARDWARE"] = json.dumps(config)
            self.harness.start_server()
            self._ready()
            self._discovered()
            wait_for("Hardware USB observations", lambda: len(self.inventory()["observations"]) >= 2, 20)
            return self
        except BaseException:
            self.__exit__(None, None, None)
            raise

    def _spawn(self, name, arguments):
        log = (self.harness.results / f"hardware-{name}.log").open("ab")
        self.logs.append(log)
        process = subprocess.Popen(arguments, stdout=log, stderr=log, start_new_session=True)
        self.processes.append(process)
        return process

    def _ready(self):
        last_capabilities = None

        def ready():
            nonlocal last_capabilities
            inventory = self.inventory()
            last_capabilities = inventory["capabilities"]
            (self.harness.results / "hardware-backend-status.json").write_text(
                json.dumps(last_capabilities, indent=2))
            return all(any(row["method"] == method and row["state"] == "present"
                           for row in inventory["capabilities"]) for method in ("usbmuxd", "bluetooth"))
        try:
            wait_for("Hardware usbmuxd and Bluetooth backends", ready, 20)
        except AssertionError as error:
            raise AssertionError(f"Hardware backend setup failed: {error}; "
                                 f"last capabilities: {json.dumps(last_capabilities)}") from error

    def _discovered(self):
        rows = {row["method"]: row for row in self.inventory()["capabilities"]}
        for method in ("usbmuxd", "bluetooth"):
            host = rows[method].get("host") or {}
            assert host.get("peer_uid") == 0 and host.get("peer_uid_source") == "discovered", rows[method]
        host = rows["bluetooth"]["host"]
        assert sorted(host.get("adapters") or []) == sorted(ADAPTERS), host
        assert host.get("adapters_source") == "discovered", host

    def _disk(self):
        source = guest_disk(self.harness)
        disk = self.harness.directory / "hardware-rootfs.ext4"
        shutil.copyfile(source, disk)
        with disk.open("r+b") as destination:
            destination.truncate(512 * 1024 * 1024)
        check = subprocess.run(["e2fsck", "-f", "-y", str(disk)], capture_output=True, timeout=60)
        assert check.returncode in (0, 1)
        subprocess.run(["resize2fs", str(disk)], check=True, capture_output=True, timeout=60)
        instructions = ["mkdir /opt/hardware"]
        for name in ("ios", "firemage-test-ble"):
            source = self.clients / name
            assert not any(char in str(source) for char in '\n\r" ')
            instructions.extend([f"write {source} /opt/hardware/{name}",
                                 f"set_inode_field /opt/hardware/{name} mode 0100755"])
        batch = disk.with_suffix(".debugfs")
        batch.write_text("\n".join(instructions) + "\n")
        subprocess.run(["debugfs", "-w", "-f", str(batch), str(disk)], check=True, capture_output=True, timeout=60)
        return disk

    def inventory(self):
        return self.harness.request("GET", "/v1/hardware")

    def enroll(self, identity, alias):
        observation = wait_for("current device observation", lambda: next(
            (item for item in self.inventory()["observations"] if identity(item["identity"])), None), 20)
        return self.harness.request("POST", "/v1/hardware/devices", {
            "observation": observation["id"], "revision": observation["revision"], "alias": alias})

    def control(self, value):
        with socket.socket(socket.AF_UNIX) as connection:
            connection.settimeout(10)
            connection.connect(str(self.control_path))
            connection.sendall(json.dumps(value).encode() + b"\n")
            with connection.makefile("rb") as stream:
                line = stream.readline(65537)
                assert len(line) <= 65536
                reply = json.loads(line)
                assert "error" not in reply, reply
                return reply

    def __exit__(self, *_):
        self.harness.stop_server()
        if self.previous is None:
            self.harness.env.pop("FIREMAGE_HARDWARE", None)
        else:
            self.harness.env["FIREMAGE_HARDWARE"] = self.previous
        if self.usb:
            (self.harness.results / "hardware-usb-counts.json").write_text(json.dumps(self.usb.snapshot(), indent=2))
            self.usb.close()
        if self.core:
            self.core.close()
        if self.denied_listener:
            self.denied_listener.shutdown()
            self.denied_listener.server_close()
            self.echo_thread.join(timeout=3)
        if hasattr(self, "control_path") and self.control_path.exists():
            with contextlib.suppress(OSError):
                (self.harness.results / "hardware-bluez-counts.json").write_text(json.dumps(self.control({"op": "status"}), indent=2))
        for process in reversed(self.processes):
            with contextlib.suppress(ProcessLookupError):
                os.killpg(process.pid, signal.SIGTERM)
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                with contextlib.suppress(ProcessLookupError):
                    os.killpg(process.pid, signal.SIGKILL)
                process.wait(timeout=5)
        for log in self.logs:
            log.close()
        self.temporary.cleanup()
        self.harness.start_server()


def bus_command(directory, config, uid):
    # D-Bus requires a passwd entry for EXTERNAL clients, including allocated test identities.
    passwd, group = directory / "passwd", directory / "group"
    passwd.write_text(f"root:x:0:0:root:/:/nonexistent\nworker:x:{uid}:{uid}:worker:/:/nonexistent\n")
    group.write_text(f"root:x:0:\nworker:x:{uid}:\n")
    return ["/usr/bin/bwrap", "--die-with-parent", "--ro-bind", "/", "/",
            "--dev-bind", "/dev", "/dev", "--bind", str(directory), str(directory),
            "--ro-bind", str(passwd), "/etc/passwd", "--ro-bind", str(group), "/etc/group",
            "--", "/usr/bin/dbus-daemon", "--nofork", "--config-file=" + str(config)]
