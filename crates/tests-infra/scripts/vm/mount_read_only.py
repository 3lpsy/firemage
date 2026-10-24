"""Read-only guest views, writable synchronization, and guest-authoritative exports."""
import contextlib
import os
import secrets
import shlex

from .accounts import OWNERS, account_userdata
from .harness import wait_for, workload_ready

PROBE = """import errno
import os
from pathlib import Path
root = Path('/readonly-input')
operations = [lambda: (root / 'new').write_bytes(b'new'),
              lambda: (root / 'data').write_bytes(b'replaced'),
              lambda: open(root / 'data', 'ab'),
              lambda: os.rename(root / 'data', root / 'renamed'),
              lambda: os.unlink(root / 'data'),
              lambda: os.chmod(root / 'data', 0o600),
              lambda: os.utime(root / 'data', None),
              lambda: os.mkdir(root / 'directory')]
for operation in operations:
    try:
        operation()
    except OSError as error:
        assert error.errno == errno.EROFS, error
    else:
        raise AssertionError('read-only guest write succeeded')
print('READ_ONLY_WRITES_DENIED')
"""


def guest_content_matches(harness, vm, path, expected, user="root"):
    from .mount_permissions import PYTHON, shell

    comparison = ("from pathlib import Path; import sys; "
                  "print('CONTENT_MATCH' if Path(sys.argv[1]).read_bytes() == "
                  "sys.argv[2].encode() else 'CONTENT_MISMATCH')")
    output = shell(harness, vm,
        f"{PYTHON} -c {shlex.quote(comparison)} {shlex.quote(path)} {shlex.quote(expected)}", user)
    markers = [line for line in output.splitlines() if line in ("CONTENT_MATCH", "CONTENT_MISMATCH")]
    assert len(markers) == 1, ("guest content comparison marker missing or duplicated", output[-2000:])
    return markers[0] == "CONTENT_MATCH"


def verify(harness, disk):
    from .mount_permissions import PYTHON, USER, attachment, shell

    inputs = harness.mount_root / "readonly-inputs"
    outputs = harness.mount_root / "readonly-outputs"
    inputs.mkdir()
    outputs.mkdir()
    (inputs / "data").write_text("initial")
    for path in [inputs, outputs, inputs / "data"]:
        os.chown(path, harness.uid_base, harness.uid_base)
    mounts = []
    vm = None
    snapshot = None
    try:
        for name, directory in [("readonly-inputs", inputs), ("readonly-outputs", outputs)]:
            mounts.append(harness.request("POST", "/v1/mounts", {
                "name": name, "source": {"kind": "local", "path": str(directory)}, "ignore": []})["id"])
        inbound = attachment(mounts[0], "/readonly-input")
        inbound.update(direction="host-to-vm", read_only=True)
        outbound = attachment(mounts[1], "/writable-output")
        outbound.update(direction="vm-to-host", read_only=True)
        script = "set -eu\nprintf 'READ_ONLY_WORKLOAD_READY\\n'\nwhile :; do sleep 1; done\n"
        vm = harness.define("readonly-mounts", script, kind="persistent", memory_mib=256,
            rootfs={"kind": "local", "path": str(disk)}, mount_init="managed-v1", web_terminal={},
            userdata=account_userdata(OWNERS) + f"{PYTHON} /tmp/read-only-probe.py\n",
            mounts=[inbound, outbound], files=[{"path": "run.sh", "content": script},
                {"path": "readonly-probe", "destination": "/tmp/read-only-probe.py", "mode": 0o644, "content": PROBE}])
        ready = workload_ready(harness, vm, "READ_ONLY_WORKLOAD_READY")
        harness.action(vm, "start")
        wait_for("readonly mounted workload", ready)
        for user in ["root", USER]:
            assert "READ_ONLY_WRITES_DENIED" in shell(harness, vm, f"{PYTHON} /tmp/read-only-probe.py", user)
        (inputs / "data").write_text("host-updated")
        wait_for("writable sync view updates read-only guest", lambda: guest_content_matches(harness, vm, "/readonly-input/data", "host-updated"))
        token = secrets.token_hex(16)
        shell(harness, vm, f"printf '%s' {token} > /writable-output/data", USER)
        wait_for("guest output reaches host", lambda: (outputs / "data").exists() and (outputs / "data").read_text() == token)
        (outputs / "data").write_text("host-edit")
        wait_for("guest content replaces host edit", lambda: (outputs / "data").read_text() == token)
        assert guest_content_matches(harness, vm, "/writable-output/data", token, USER)
        try:
            harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": [outbound]})
        except AssertionError as error:
            assert "Stop the VM" in str(error), error
        else:
            raise AssertionError("running VM removed a read-only view")
        harness.action(vm, "stop")
        harness.state(vm, "stopped")
        ready = workload_ready(harness, vm, "READ_ONLY_WORKLOAD_READY")
        harness.action(vm, "start")
        wait_for("read-only mounts after ordinary stop/start", ready)
        assert "READ_ONLY_WRITES_DENIED" in shell(harness, vm, f"{PYTHON} /tmp/read-only-probe.py")
        harness.action(vm, "pause")
        snapshot = harness.request("POST", f"/v1/vms/{vm}/snapshots", {"alias": "readonly-mounts"})
        harness.action(vm, "stop")
        (inputs / "data").write_text("after-restore")
        harness.request("POST", f"/v1/vms/{vm}/snapshots/restore", {"snapshot_id": snapshot["id"]})
        harness.action(vm, "resume")
        wait_for("read-only view after snapshot restore", lambda: guest_content_matches(harness, vm, "/readonly-input/data", "after-restore"))
        assert "READ_ONLY_WRITES_DENIED" in shell(harness, vm, f"{PYTHON} /tmp/read-only-probe.py")
        harness.action(vm, "stop")
        harness.state(vm, "stopped")
        spec = harness.request("GET", f"/v1/vms/{vm}")["spec"]
        spec["mounts"] = []
        spec["userdata"] = account_userdata(OWNERS)
        harness.request("PUT", f"/v1/vms/{vm}", spec)
        ready = workload_ready(harness, vm, "READ_ONLY_WORKLOAD_READY")
        harness.action(vm, "start")
        wait_for("plain boot retires previous read-only proof", ready)
        shell(harness, vm, "printf writable > /readonly-input/data", USER)
        print("PASS read-only mounts: userdata/root/non-root denial, writable sync view, guest export authority, live-change rejection, stop/start, snapshot restore and later plain boot", flush=True)
    finally:
        if vm:
            with contextlib.suppress(Exception):
                harness.action(vm, "stop")
                harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": []})
        if snapshot:
            with contextlib.suppress(Exception):
                harness.request("DELETE", f"/v1/snapshots/{snapshot['id']}")
        for mount in mounts:
            with contextlib.suppress(Exception):
                harness.request("DELETE", f"/v1/mounts/{mount}")
