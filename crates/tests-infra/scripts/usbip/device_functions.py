"""Kernel gadget functions with reproducible, non-physical test backing data."""
import os
from pathlib import Path
import struct
import subprocess

from .common import wait_for
from .functionfs import FunctionFs


FUNCTIONS = {"hid": "hid.proof", "storage": "mass_storage.proof", "vendor": "ffs", "ecm": "ecm.proof"}
HID_REPORT = bytes.fromhex("0600ff0901a101150026ff007508950809018102950809019102c0")
STORAGE_BYTES = 64 * 1024 * 1024
STORAGE_OFFSET = 1024 * 1024


def configure(device):
    name = "ffs." + device.serial.removeprefix("fm-proof-") if device.kind == "vendor" else FUNCTIONS[device.kind]
    function = device.root / "functions" / name
    function.mkdir()
    device.function = function
    if device.kind == "hid":
        values = {"protocol": "0", "subclass": "0", "report_length": "8", "no_out_endpoint": "0"}
        (function / "report_desc").write_bytes(HID_REPORT)
    elif device.kind == "storage":
        device.storage_file = device.directory / "storage.img"
        storage(device.storage_file)
        values = {"stall": "1", "lun.0/removable": "1", "lun.0/ro": "0", "lun.0/cdrom": "0",
                  "lun.0/file": str(device.storage_file)}
    elif device.kind == "vendor":
        device.userspace = FunctionFs(device)
        device.userspace.start()
        values = {}
    else:
        values = {"host_addr": "02:00:00:00:23:01", "dev_addr": "02:00:00:00:23:02"}
    for name, value in values.items():
        (function / name).write_text(value)
    return function


def storage(path):
    """One ext4 partition allows busy-descendant checks without touching host disks."""
    with path.open("xb") as output:
        output.truncate(STORAGE_BYTES)
        entry = struct.pack("<B3sB3sII", 0, bytes(3), 0x83, bytes(3), STORAGE_OFFSET // 512,
                            (STORAGE_BYTES - STORAGE_OFFSET) // 512)
        output.seek(446)
        output.write(entry)
        output.seek(510)
        output.write(b"\x55\xaa")
    subprocess.run(["mkfs.ext4", "-q", "-F", "-b", "4096", "-L", "fm-usb-proof", "-E",
                    f"offset={STORAGE_OFFSET}", str(path), str((STORAGE_BYTES - STORAGE_OFFSET) // 4096)],
                   check=True, capture_output=True, timeout=30)


def node(device):
    if device.kind == "hid":
        major, minor = map(int, (device.function / "dev").read_text().split(":"))
        def find():
            for path in Path("/dev").glob("hidg*"):
                info = path.stat()
                if os.major(info.st_rdev) == major and os.minor(info.st_rdev) == minor:
                    return path
        device.hid_node = wait_for("test-owned HID gadget node", find)
    elif device.kind == "storage":
        def partitions():
            values = list(device.device.glob("*/host*/target*/*/block/*/*/partition"))
            return [Path("/dev") / item.parent.name for item in values]
        values = wait_for("test-owned USB storage partition", partitions)
        assert len(values) == 1, values
        device.partition = values[0]
    elif device.kind == "ecm":
        def interfaces():
            return [item.name for item in device.device.glob("*/net/*")]
        values = wait_for("test-owned ECM host interface", interfaces)
        assert len(values) == 1, values
