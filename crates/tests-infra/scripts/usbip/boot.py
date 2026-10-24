"""Raw Firecracker boot with the exact hardware kernel and no guest network."""
import http.client
import json
from pathlib import Path
import shutil
import socket
import subprocess
from types import SimpleNamespace

from .common import wait_for
from vm.fixture import prepare
from vm.service_maps_fixture import guest_disk


class UnixConnection(http.client.HTTPConnection):
    def __init__(self, path):
        super().__init__("localhost", timeout=10)
        self.path = str(path)

    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.settimeout(self.timeout)
        self.sock.connect(self.path)


class Guest:
    def __init__(self, directory, kernel, helper, results):
        self.directory, self.kernel, self.helper, self.results = directory, kernel, helper, results
        self.process = self.log = None
        self.vsock = directory / "vsock.sock"

    def __enter__(self):
        try:
            rootfs = self.directory / "prepared-rootfs.ext4"
            # Shared preparation fixes warm-image ownership before the production helper checks its ancestors.
            prepare(Path("/opt/firemage/fixtures/rootfs.ext4"), rootfs, self.helper)
            fixture = SimpleNamespace(directory=self.directory, rootfs=rootfs)
            disk = guest_disk(fixture)
            seed = self.directory / "seed"
            seed.mkdir()
            seed.chmod(0o755)
            shutil.copyfile(Path(__file__).with_name("guest.py"), seed / "usbip-guest.py")
            shutil.copyfile(Path(__file__).with_name("guest_security.py"), seed / "guest_security.py")
            shutil.copyfile(Path(__file__).with_name("iso_guest.py"), seed / "iso_guest.py")
            shutil.copyfile(Path(__file__).with_name("usbfs_guest.py"), seed / "usbfs_guest.py")
            shutil.copyfile(self.helper, seed / "firemage-guest")
            (seed / "firemage-guest").chmod(0o755)
            (seed / "guest-control.json").write_text(json.dumps({"generation": 0, "mounts": [], "terminal": None}))
            (seed / "guest-control.json").chmod(0o600)
            (seed / "run.sh").write_text(
                "set -eu\nunset LD_LIBRARY_PATH LD_PRELOAD\n"
                "/firemage/input/firemage-guest --control /firemage/input/guest-control.json &\n"
                "helper_pid=$!\nboot_id=$(cat /proc/sys/kernel/random/boot_id)\ni=0\n"
                "while [ \"$(cat /run/firemage-control/ready 2>/dev/null || true)\" != \"$boot_id\" ]; do\n"
                "  kill -0 \"$helper_pid\"\n  [ \"$i\" -lt 100 ]\n  i=$((i + 1))\n  sleep 0.1\ndone\n"
                "export PYTHONHOME=/opt/service-python PYTHONDONTWRITEBYTECODE=1\n"
                "export PYTHONPATH=/opt/service-python/stdlib.zip:/opt/service-python/dynload\n"
                "exec /opt/service-python/loader --inhibit-cache --library-path /opt/service-python/lib "
                "/opt/service-python/python3 /firemage/input/usbip-guest.py\n")
            seed_disk = self.directory / "seed.ext4"
            with seed_disk.open("wb") as output:
                output.truncate(32 * 1024 * 1024)
            subprocess.run(["mkfs.ext4", "-q", "-F", "-d", str(seed), str(seed_disk)], check=True, timeout=30)
            self.log = (self.results / "usbip-guest.log").open("wb")
            self.api = self.directory / "firecracker.sock"
            self.process = subprocess.Popen(["firecracker", "--api-sock", str(self.api)], stdout=self.log, stderr=self.log)
            wait_for("Firecracker API", self.api.exists)
            self.put("/machine-config", {"vcpu_count": 1, "mem_size_mib": 512})
            self.put("/boot-source", {"kernel_image_path": str(self.kernel),
                "boot_args": "console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw init=/init"})
            for name, path, root in (("rootfs", disk, True), ("seed", seed_disk, False)):
                self.put("/drives/" + name, {"drive_id": name, "path_on_host": str(path),
                                           "is_root_device": root, "is_read_only": not root})
            self.put("/vsock", {"guest_cid": 71, "uds_path": str(self.vsock)})
            self.put("/actions", {"action_type": "InstanceStart"})
            wait_for("production guest helper and serial probe", lambda: "USBIP_GUEST_READY" in
                     (self.results / "usbip-guest.log").read_text(errors="replace"), 45)
            return self
        except BaseException:
            self.__exit__(None, None, None)
            raise

    def put(self, path, value):
        connection = UnixConnection(self.api)
        try:
            connection.request("PUT", path, json.dumps(value), {"Content-Type": "application/json"})
            response = connection.getresponse()
            body = response.read()
            assert response.status == 204, (path, response.status, body)
        finally:
            connection.close()

    def __exit__(self, *_):
        if self.process and self.process.poll() is None:
            self.process.kill()
            self.process.wait(timeout=10)
        if self.log:
            self.log.close()
