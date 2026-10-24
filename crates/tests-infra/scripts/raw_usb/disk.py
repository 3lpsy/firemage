"""Image-owned mdev policy for unprivileged VHCI class and raw USB access."""
from pathlib import Path
import re
import shutil
import subprocess

from vm.service_maps_fixture import guest_disk


POLICY = r"DEVPATH=/devices/platform/vhci_hcd\.[0-9]+/usb[0-9]+/[0-9]+-[0-9]+(/.*)?;.* 0:2000 0660" + "\n"


def prepare(harness):
    disk = harness.directory / "raw-usb-rootfs.ext4"
    shutil.copyfile(guest_disk(harness), disk)
    source = Path(__file__).parents[1] / "vm/init.sh"
    init = harness.directory / "raw-usb-init"
    init.write_text(source.read_text().replace("mkdir -p /firemage/input /firemage/output", """
/bin/busybox mdev -s
/bin/busybox mdev -df > /run/raw-mdev.log 2>&1 &
printf '%s\\n' "$!" > /run/raw-mdev.pid
mkdir -p /firemage/input /firemage/output"""))
    policy = harness.directory / "raw-mdev.conf"
    policy.write_text(POLICY)
    commands = ["mkdir /etc"]
    for source, target, mode in ((init, "/init", "0100755"), (policy, "/etc/mdev.conf", "0100644")):
        commands += [f"rm {target}", f"write {source} {target}", f"set_inode_field {target} uid 0",
                     f"set_inode_field {target} gid 0", f"set_inode_field {target} mode {mode}"]
    commands += ["set_inode_field /etc uid 0", "set_inode_field /etc gid 0", "set_inode_field /etc mode 040755"]
    batch = harness.directory / "raw-image.debugfs"
    batch.write_text("\n".join(commands) + "\n")
    subprocess.run(["debugfs", "-w", "-f", batch, disk], check=True, capture_output=True, timeout=30)
    for target in ("/init", "/etc/mdev.conf"):
        result = subprocess.run(["debugfs", "-R", f"stat {target}", disk], check=True,
                                capture_output=True, text=True, timeout=10).stdout
        assert re.search(r"User:\s+0\s+Group:\s+0\b", result), result
    return disk


def files():
    script = ("set -eu\nunset LD_LIBRARY_PATH LD_PRELOAD\n"
              "export PYTHONHOME=/opt/service-python PYTHONDONTWRITEBYTECODE=1\n"
              "export PYTHONPATH=/firemage/input:/opt/service-python/stdlib.zip:/opt/service-python/dynload\n"
              "exec /opt/service-python/loader --inhibit-cache --library-path /opt/service-python/lib "
              "/opt/service-python/python3 /firemage/input/raw-guest.py\n")
    return [{"path": "run.sh", "content": script},
            {"path": "raw-guest.py", "content": Path(__file__).with_name("guest.py").read_text()},
            {"path": "raw_permissions.py", "content": Path(__file__).with_name("permissions.py").read_text()},
            {"path": "raw_classes.py", "content": Path(__file__).with_name("classes_guest.py").read_text()},
            {"path": "raw_iso.py", "content": (Path(__file__).parents[1] / "usbip/iso_guest.py").read_text()},
            {"path": "raw_services.py", "content": (Path(__file__).parents[1] / "vm/hardware_guest.py").read_text()}]
