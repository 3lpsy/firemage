"""Production catalog/guest helpers around test-owned physical USB observations."""
import contextlib
import hashlib
import json
import os
from pathlib import Path
import shutil
import time
import uuid

from usbip.common import connect, line
from usbip.gadget import Gadget
from usbip.usbfs_fd import interfaces
from vm.harness import wait_for
from vm.database import read_snapshot
from vm.security import socket_process
from . import disk
from .diagnostics import record_failure


def vm_process(data, vm):
    # API socket names are random; validate the persisted assignment against the actual peer and jail.
    rows = read_snapshot(data / "firemage.db", "SELECT socket,pid,process_start FROM vms WHERE id=?",
                         (vm,), deadline=time.monotonic() + 5)
    row = rows[0] if rows else None
    assert row and row[1] and row[2], f"VM {vm} has no running process identity"
    api, expected_pid, expected_start = row
    assert Path(api).parent.samefile(data / "sockets"), f"VM {vm} has an unexpected API socket path"
    pid = socket_process(api)
    assert pid == expected_pid, f"VM {vm} API socket belongs to a different process"
    process = Path(f"/proc/{pid}")
    fields = (process / "stat").read_text().rsplit(") ", 1)[1].split()
    boot = Path("/proc/sys/kernel/random/boot_id").read_text().strip()
    assert fields[0] not in ("Z", "X", "x") and f"{boot}:{fields[19]}" == expected_start, "VMM identity changed"
    assert (process / "root").samefile(data / "jailer/firecracker" / vm / "root"), "VMM belongs to a different jail"
    return pid


class Fixture:
    def __init__(self, harness, *, report_name="raw-usb-acceptance.json"):
        self.harness = harness
        self.report_name = report_name
        self.previous = harness.env.get("FIREMAGE_HARDWARE")
        self.guests, self.gadgets, self.devices = [], [], []
        self.report = {"physical_device_compatibility": "not established by emulation"}

    def __enter__(self):
        try:
            kernel = Path(os.environ["FIREMAGE_HARDWARE_KERNEL"]).resolve(strict=True)
            assert kernel.is_file(), "required candidate hardware kernel is missing"
            assert Path("/dev/bus/usb").is_dir(), "required host USBFS device nodes are missing"
            assert Path("/sys/fs/cgroup/cgroup.controllers").is_file(), "raw USB requires cgroup v2"
            assert len(list(Path("/sys/class/udc").glob("dummy_udc.*"))) >= 2, "raw USB acceptance requires dummy_hcd num=4"
            self.report["kernel_sha256"] = hashlib.sha256(kernel.read_bytes()).hexdigest()
            shutil.copyfile(kernel, self.harness.kernel_dir / "hardware")
            self.disk = disk.prepare(self.harness)
            self.harness.stop_server()
            self.harness.env["FIREMAGE_HARDWARE"] = json.dumps({"uid": self.harness.uid_base,
                "gid": self.harness.uid_base, "raw_usb": {"enabled": True}})
            self.harness.start_server()
            capabilities = self.inventory()["capabilities"]
            assert any(item["method"] == "raw-usb" and item["state"] == "present" for item in capabilities), capabilities
            return self
        except BaseException as error:
            self.__exit__(type(error), error, error.__traceback__)
            raise

    def gadget(self, serial=None):
        gadget = Gadget(serial)
        gadget.__enter__()
        self.gadgets.append(gadget)
        assert gadget.host_exchange() == 2816
        gadget.host_configuration = (gadget.device / "bConfigurationValue").read_text().strip()
        gadget.host_interfaces = interfaces(gadget.device)
        return gadget

    def inventory(self):
        return self.harness.request("GET", "/v1/hardware")

    def enroll(self, gadget, alias):
        item = wait_for("raw USB observation", lambda: next((item for item in self.inventory()["observations"]
            if item["identity"]["kind"] == "raw-usb" and item["identity"].get("serial") == gadget.serial), None))
        return self.enroll_observation(item, alias)

    def enroll_observation(self, item, alias):
        device = self.harness.request("POST", "/v1/hardware/devices", {
            "observation": item["id"], "revision": item["revision"], "alias": alias})
        self.devices.append(device["id"])
        return device

    def __exit__(self, _kind, primary, _traceback):
        errors = []
        if primary is not None:
            record_failure(self, primary)
        if self.harness.server is None:
            try:
                self.harness.start_server()
            except Exception as error:
                errors.append(str(error))
        for guest in reversed(self.guests):
            try:
                guest.close()
            except Exception as error:
                errors.append(f"guest cleanup: {error}")
        for device in self.devices:
            try:
                row = self.harness.request("GET", f"/v1/hardware/devices/{device}")
                self.harness.request("DELETE", f"/v1/hardware/devices/{device}?revision={row['revision']}")
            except Exception as error:
                errors.append(f"catalog cleanup: {error}")
        try:
            self.harness.stop_server()
        except Exception as error:
            errors.append(f"daemon cleanup: {error}")
        for gadget in reversed(self.gadgets):
            try:
                assert (gadget.device / "driver").resolve(strict=True) == gadget.original_driver
                assert (gadget.device / "bConfigurationValue").read_text().strip() == gadget.host_configuration
                assert interfaces(gadget.device) == gadget.host_interfaces, "host USB interface state was not restored"
            except Exception as error:
                errors.append(str(error))
            try:
                gadget.__exit__(_kind, primary, _traceback)
            except Exception as error:
                errors.append(f"gadget cleanup: {error}")
        try:
            parent = Path("/sys/fs/cgroup") / (self.harness.cgroup_parent + "-usb")
            assert not parent.exists() or not list(parent.glob("usb-*")), "raw USB cleanup retained lease cgroups"
            if parent.exists():
                parent.rmdir()
        except Exception as error:
            errors.append(f"USB worker cleanup: {error}")
        if self.previous is None:
            self.harness.env.pop("FIREMAGE_HARDWARE", None)
        else:
            self.harness.env["FIREMAGE_HARDWARE"] = self.previous
        try:
            self.harness.start_server()
        except Exception as error:
            errors.append(f"daemon restoration: {error}")
        self.report["cleanup_errors"] = errors
        (self.harness.results / self.report_name).write_text(json.dumps(self.report, indent=2) + "\n")
        if errors:
            if primary is not None:
                primary.add_note(f"raw USB cleanup failed: {errors}")
            else:
                raise AssertionError(f"raw USB cleanup failed: {errors}")


class Guest:
    def __init__(self, fixture, name, network=None):
        self.fixture, self.harness = fixture, fixture.harness
        self.data = self.harness.data
        self.vm = self.pid = self.vsock = self.boot = None
        fixture.guests.append(self)
        inputs = disk.files()
        options = {"network": network} if network else {}
        self.vm = self.harness.define(name, inputs[0]["content"], kind="persistent", memory_mib=512,
            kernel={"kind": "kernel", "name": "hardware"}, rootfs={"kind": "local", "path": str(fixture.disk)},
            security={"mode": "jailed"}, mount_init="managed-v1", files=inputs, **options)
        self.harness.action(self.vm, "start")
        wait_for("managed raw USB guest", lambda: "FIREMAGE_RAW_USB_READY" in self.harness.console(self.vm))
        self.refresh_transport()
        self.boot = self.call({"op": "status"})["boot"]
        if network is None:
            assert self.call({"op": "status"})["network"] == ["lo"], "raw fixture unexpectedly requires a network"

    def refresh_transport(self):
        self.pid = vm_process(self.data, self.vm)
        self.vsock = Path(f"/proc/{self.pid}/root/shell/vsock.sock")
        return self.pid

    def call(self, request, allow_error=False, *, timeout=15):
        assert self.vsock is not None, "guest probe transport is not initialized"
        with connect(self.vsock, 53, timeout=timeout) as connection:
            connection.sendall(json.dumps(request).encode() + b"\n")
            result = json.loads(line(connection))
            assert allow_error or "error" not in result, result
            return result

    def status(self):
        return self.harness.request("GET", f"/v1/vms/{self.vm}/hardware")

    def grants(self, devices, recording=True, allow_error=False, *, check_boot=True):
        current = self.status()
        old = {grant["device"]: grant["id"] for grant in current["desired"]["grants"]}
        grants = [{"id": old.get(item["id"], str(uuid.uuid4())), "device": item["id"], "access": "raw-usb"} for item in devices]
        result = self.harness.request("PUT", f"/v1/vms/{self.vm}/hardware", {
            "revision": current["revision"], "desired": {"grants": grants, "recording": recording}})
        assert allow_error or not result["error"], result
        assert result["endpoints"] == current["endpoints"], "raw grant edit changed reserved service ports"
        if check_boot and self.harness.request("GET", f"/v1/vms/{self.vm}")["state"] == "running":
            assert self.call({"op": "status"})["boot"] == self.boot, "raw grant edit rebooted VM"
        return result

    def attached(self, gadget):
        return wait_for("guest raw/class device enumeration", lambda: next((item for item in self.call({"op": "status"})["devices"]
            if item["serial"] == gadget.serial and item["nodes"]), None), 30)

    def open(self, gadget, name):
        self.attached(gadget)
        gadget.start_echo()
        wait_for("image mdev grants raw/class node access", lambda: self.access(gadget), 15)
        result = self.call({"op": "stream-open", "name": name, "serial": gadget.serial})
        assert result["opened"] and result["uid"] == 2000, result
        return self.exchange(name)

    def access(self, gadget):
        result = self.call({"op": "access", "serial": gadget.serial, "uid": 2000}, allow_error=True)
        return result if "error" not in result else None

    def exchange(self, name):
        result = self.call({"op": "stream-exchange", "name": name})
        assert result["bytes"] == 16384 and result["uid"] == 2000, result
        return result

    def close(self):
        if self.vm is None:
            return
        errors = []
        # Authority withdrawal must work even when boot failed before the guest probe connected.
        for label, operation in (("revoke", lambda: self.grants([], recording=False, check_boot=False)),
                                 ("stop", lambda: self.harness.action(self.vm, "stop")),
                                 ("delete", lambda: self.harness.request("DELETE", f"/v1/vms/{self.vm}"))):
            try:
                operation()
                if label == "delete":
                    self.harness.vms.remove(self.vm)
                    self.vm = None
            except Exception as error:
                errors.append(f"{label}: {error}")
        if errors:
            raise AssertionError(f"raw guest cleanup failed: {errors}")
