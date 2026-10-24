"""Transfer, crash and replacement cases for the isolated USBFS host adapter."""
import array
import ctypes
import errno
import fcntl
import json
import os
from pathlib import Path
import select
import signal
import subprocess
import sys
import uuid

from . import control
from .common import request, wait_for
from .usbfs_host import Claim, identity, open_usb, CLAIM_PORT, RELEASE_PORT
from .usbfs_guest import Control
from .usbfs_death import during_reset


def start(arguments, results, guest, gadget, mode):
    group = Path("/sys/fs/cgroup") / ("fm-usbfs-proof-" + uuid.uuid4().hex)
    group.mkdir()
    environment = dict(os.environ, FIREMAGE_USBFS_PROOF_CGROUP=str(group))
    hello, log = None, None
    try:
        hello = control.prepare(guest.vsock, gadget.devid, gadget.speed)
        with control.handoff(guest.vsock, hello) as data:
            control.attached(guest.vsock, hello)
            log = (results / ("usbfs-supervisor-" + mode + ".log")).open("ab")
            child = subprocess.Popen([sys.executable, "-m", "usbip.usbfs_supervisor", gadget.busid, gadget.serial,
                str(data.fileno()), str(arguments.relay), str(arguments.adapter), str(results), mode],
                cwd=Path(__file__).parents[1], env=environment, pass_fds=(data.fileno(),),
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log, text=True)
        return child, log, hello, group
    except BaseException as primary:
        for action in (lambda: log.close() if log else None, lambda: stop_group(group),
                       lambda: control.detach(guest.vsock, hello) if hello else None):
            try:
                action()
            except Exception as error:
                primary.add_note(f"USBFS startup cleanup: {error}")
        raise


def readiness(child):
    assert select.select([child.stdout], [], [], 20)[0], "USBFS lease owner startup timed out"
    value = child.stdout.readline(4096)
    assert value, "USBFS lease owner exited before readiness; inspect supervisor logs"
    ready = json.loads(value)
    assert ready["ready"] and ready["owner"] == child.pid, ready
    return ready


def pidfd(pid, parent):
    descriptor = os.pidfd_open(pid)
    try:
        assert int(Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[1]) == parent
        return descriptor
    except BaseException:
        os.close(descriptor)
        raise


def port_free(saved):
    descriptor = open_usb(saved.hub, saved.hub_key)
    try:
        fcntl.ioctl(descriptor, CLAIM_PORT, array.array("I", [saved.port]))
        fcntl.ioctl(descriptor, RELEASE_PORT, array.array("I", [saved.port]))
    finally:
        os.close(descriptor)


def finish(child):
    child.stdin.write("finish\n")
    child.stdin.flush()
    assert child.wait(timeout=25) == 0, "USBFS lease owner failed cleanup"


def cleanup(child, log, guest, hello, saved, group):
    errors = []
    if child.poll() is None:
        child.kill()
    try:
        child.wait(timeout=10)
    except Exception as error:
        errors.append(str(error))
    try:
        stop_group(group)
    except Exception as error:
        errors.append(str(error))
    for stream in (child.stdin, child.stdout, log):
        try:
            stream.close()
        except Exception as error:
            errors.append(str(error))
    try:
        control.detach(guest.vsock, hello)
    except Exception as error:
        errors.append(str(error))
    try:
        if not group.exists():
            saved.restore()
    except Exception as error:
        errors.append(str(error))
    assert not errors, errors


def attachment(arguments, results, guest, gadget, mode, report):
    gadget.stop_echo()
    saved = Claim(gadget)
    child, log, hello, group = start(arguments, results, guest, gadget, mode)
    handles = []
    primary = None
    try:
        if mode == "partial":
            assert child.wait(timeout=20) == 0
            port_free(saved)
            assert saved.restore()
            report["partial_host_recovery_bytes"] = gadget.host_exchange()
            return
        ready = readiness(child)
        for name in ("adapter", "relay"):
            handles.append(pidfd(ready[name], child.pid))
        handles.append(pidfd(ready["relay_worker"], ready["relay"]))
        handles.append(pidfd(ready["adapter_worker"], ready["adapter"]))
        wait_for("USBFS guest CDC enumeration", lambda: request(guest.vsock, {"op": "status"})["nodes"], 30)
        gadget.start_echo()
        assert request(guest.vsock, {"op": "exchange"})["bytes"] == 16384
        gadget.stop_echo()
        mutation = request(guest.vsock, {"op": "usbfs-configure"})
        assert mutation["configuration"] > 0 and mutation["alternates"] >= 2, mutation
        gadget.start_echo()
        assert request(guest.vsock, {"op": "exchange"})["bytes"] == 16384
        gadget.stop_echo()
        if mode == "adapter":
            signal.pidfd_send_signal(handles[0], signal.SIGKILL)
        elif mode == "worker":
            signal.pidfd_send_signal(handles[2], signal.SIGKILL)
        elif mode == "mutation":
            report["mutation_death"] = during_reset(group, child, guest)
        elif mode == "daemon":
            child.kill()
            child.wait(timeout=10)
        else:
            control.detach(guest.vsock, hello)
        wait_for("USBFS guest disconnect", lambda: not request(guest.vsock, {"op": "status"})["nodes"], 20)
        if mode in ("daemon", "mutation"):
            for handle in handles:
                assert select.select([handle], [], [], 10)[0], "parent death retained adapter or relay supervisor"
            stop_group(group)
            port_free(saved)
            assert saved.restore(), "original device disappeared during daemon recovery"
        else:
            finish(child)
            result = json.loads((results / ("usbfs-" + mode + ".json")).read_text())
            assert result["restored_original"] and not result["cleanup_errors"], result
            assert all(count >= 2 for count in result["layout_confirmations"]), result
            report[mode + "_layout_confirmations"] = result["layout_confirmations"]
        report[mode + "_host_recovery_bytes"] = gadget.host_exchange()
        report[mode + "_guest_bytes"] = 32768
        print(f"PASS USBFS {mode}: production guest/control/validator, repeated configuration, serial bytes and host recovery", flush=True)
    except BaseException as error:
        primary = error
        raise
    finally:
        for handle in handles:
            os.close(handle)
        try:
            cleanup(child, log, guest, hello, saved, group)
        except Exception as error:
            if primary is None:
                raise
            primary.add_note(f"USBFS attachment cleanup: {error}")


def replacement(arguments, results, guest, gadget, report):
    gadget.stop_echo()
    saved = Claim(gadget)
    child, log, hello, group = start(arguments, results, guest, gadget, "replacement")
    old = None
    primary = None
    try:
        readiness(child)
        wait_for("replacement-case guest CDC", lambda: request(guest.vsock, {"op": "status"})["nodes"], 30)
        old = open_usb(saved.device, saved.key)
        (gadget.root / "UDC").write_text("\n")
        wait_for("original physical connection removed", lambda: gadget._find() is None)
        wait_for("unplug revokes guest transport", lambda: not request(guest.vsock, {"op": "status"})["nodes"])
        gadget.serial += "-replacement"
        (gadget.root / "strings/0x409/serialnumber").write_text(gadget.serial)
        (gadget.root / "UDC").write_text(gadget.controller)
        current = wait_for("different connection at same physical port", gadget._find)
        assert current.name == saved.device.name and identity(current) != saved.key
        assert int((current / "bConfigurationValue").read_text().strip() or "0") == 0
        buffer = ctypes.create_string_buffer(18)
        request_value = Control(0x80, 6, 0x100, 0, 18, 1000, ctypes.addressof(buffer))
        libc = ctypes.CDLL(None, use_errno=True)
        assert libc.ioctl(old, 0xc0185500, ctypes.byref(request_value)) == -1
        assert ctypes.get_errno() == errno.ENODEV, "old device FD operated a replacement"
        os.close(old)
        old = None
        finish(child)
        result = json.loads((results / "usbfs-replacement.json").read_text())
        assert result["restored_original"] is False and not result["cleanup_errors"], result
        saved.restore_replacement()
        assert gadget.host_exchange() == 2816
        assert (gadget.device / "bConfigurationValue").read_text().strip() == "1", "replacement reused old configuration"
        assert not request(guest.vsock, {"op": "status"})["nodes"], "replacement inherited old guest grant"
        report.update(unplug_revokes=True, old_fd_rejects_replacement=True,
                      replacement_host_only_restore=True, replacement_needs_new_grant=True)
        print("PASS USBFS replacement: old FD expires, same-port replacement stays outside guest authority, fresh host-only repair succeeds", flush=True)
    except BaseException as error:
        primary = error
        raise
    finally:
        if old is not None:
            os.close(old)
        try:
            cleanup(child, log, guest, hello, saved, group)
        except Exception as error:
            if primary is None:
                raise
            primary.add_note(f"USBFS replacement cleanup: {error}")


def stop_group(group):
    if not group.exists():
        return
    assert str(os.getpid()) not in (group / "cgroup.procs").read_text().split(), "proof cannot kill itself"
    (group / "cgroup.kill").write_text("1")
    wait_for("all USBFS descendants exited before host restoration",
             lambda: "populated 0" in (group / "cgroup.events").read_text(), 15)
    group.rmdir()
