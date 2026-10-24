"""Real HID, vendor control/bulk, storage and host network-busy acceptance."""
import concurrent.futures
import os
from pathlib import Path
import select
import subprocess
import uuid

from usbip.devices import Device
from vm.harness import wait_for
from .network import verify as network_busy


def verify(fixture, guest):
    for kind in ("hid", "vendor", "storage", "ecm"):
        with Device(kind) as physical:
            device = fixture.enroll(physical, "raw-" + kind)
            primary = None
            try:
                if kind == "ecm":
                    network_busy(fixture, guest, physical, device, denied)
                    continue
                if kind == "storage":
                    mounted_busy(fixture, guest, physical, device)
                guest.grants([device])
                wait_for(f"guest USB {kind} class enumeration", lambda: observed(guest, physical, kind), 30)
                wait_for("class permissions applied by image mdev", lambda: guest.access(physical), 15)
                denied_access = guest.call({"op": "access", "serial": physical.serial, "uid": 2001})
                assert denied_access["denied"] >= 1, denied_access
                request = {"op": "class", "kind": kind, "serial": physical.serial}
                if kind == "hid":
                    payload = bytes(range(8))
                    assert guest.call({"op": "hid-open", "name": "hid", "serial": physical.serial})["opened"]
                    request = {"op": "hid-exchange", "name": "hid", "payload": payload.hex()}
                    with concurrent.futures.ThreadPoolExecutor(max_workers=1) as executor:
                        exchange = executor.submit(hid, physical, payload)
                        result = guest.call(request)
                        assert exchange.result(timeout=15) == payload
                        assert result["interrupt_bytes"] == 8
                    guest.call({"op": "stream-close", "name": "hid"})
                else:
                    result = guest.call(request)
                    assert result["bulk_bytes" if kind == "vendor" else "storage_bytes"] == 4096, result
                assert result["uid"] == 2000, result
                fixture.report[kind] = result
            except BaseException as error:
                primary = error
                # Capture guest evidence before revocation and VM deletion remove the failed class.
                evidence = {"kind": kind, "serial": physical.serial, "error": str(error)[:4096]}
                for name, read in (("hardware", guest.status),
                                   ("guest", lambda: guest.call({"op": "diagnostics"}, allow_error=True))):
                    try:
                        evidence[name] = read()
                    except Exception as diagnostic:
                        evidence[name + "_error"] = str(diagnostic)[:1024]
                fixture.report["class_failure"] = evidence
                raise
            finally:
                try:
                    guest.grants([])
                except Exception as error:
                    fixture.report.setdefault("class_cleanup_errors", []).append(str(error))
                    if primary is None:
                        raise
                    primary.add_note(f"USB {kind} class revocation failed: {error}")
    print("PASS raw USB classes: unprivileged HID interrupts, vendor control/bulk, storage writes; busy network and private-mount storage rejected", flush=True)


def observed(guest, physical, kind):
    return next((item for item in guest.call({"op": "status"})["devices"]
                 if item["serial"] == physical.serial and (item["nodes"] or kind == "vendor")), None)


def hid(physical, payload):
    descriptor = os.open(physical.hid_node, os.O_RDWR | os.O_NONBLOCK)
    try:
        assert select.select([], [descriptor], [], 10)[1], "HID gadget write timed out"
        assert os.write(descriptor, payload) == len(payload)
        assert select.select([descriptor], [], [], 10)[0], "HID gadget output timed out"
        return os.read(descriptor, 64)
    finally:
        os.close(descriptor)


def denied(guest, device):
    result = guest.grants([device], allow_error=True)
    assert result["pending"] and result["error"] and result["active_connections"] == 0, result
    guest.grants([])


def mounted_busy(fixture, guest, physical, device):
    mount = fixture.harness.directory / ("raw-mount-" + uuid.uuid4().hex)
    mount.mkdir()
    script = 'mount "$1" "$2"; printf "ready\\n"; read -r end; umount "$2"'
    child = subprocess.Popen(["unshare", "--mount", "--propagation", "private", "sh", "-eu", "-c",
                              script, "raw-mount", str(physical.partition), str(mount)],
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        assert select.select([child.stdout], [], [], 10)[0], "private storage mount timed out"
        assert child.stdout.readline() == "ready\n", child.stderr.read()
        denied(guest, device)
        assert physical.partition.exists(), "rejected mount lost its device"
        fixture.report["private_namespace_mounted_partition_denied"] = True
    finally:
        if child.poll() is None:
            child.stdin.write("done\n")
            child.stdin.flush()
        try:
            output, error = child.communicate(timeout=10)
            assert child.returncode == 0, (output, error)
        finally:
            if child.poll() is None:
                child.kill()
                child.wait(timeout=5)
            mount.rmdir()
