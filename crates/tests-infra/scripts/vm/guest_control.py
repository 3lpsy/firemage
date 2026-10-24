"""Privilege enforcement across optional service enable, disable and helper failure."""
import contextlib
from pathlib import Path
import re

from .harness import wait_for
from .service_maps_fixture import guest_disk


def verify(harness):
    from .cli_shell import Shell

    script = ("set -eu\nunset LD_LIBRARY_PATH LD_PRELOAD\n"
              "export PYTHONHOME=/opt/service-python PYTHONDONTWRITEBYTECODE=1\n"
              "export PYTHONPATH=/opt/service-python/stdlib.zip:/opt/service-python/dynload\n"
              "exec /opt/service-python/loader --inhibit-cache --library-path /opt/service-python/lib "
              "/opt/service-python/python3 /firemage/input/control-probe.py\n")
    vm = harness.define("guest-control-privileges", script, kind="persistent", memory_mib=256,
        rootfs={"kind": "local", "path": str(guest_disk(harness))}, mount_init="managed-v1",
        files=[{"path": "run.sh", "content": script}, {"path": "control-probe.py",
            "content": Path(__file__).with_name("guest_control_guest.py").read_text()}])

    def count():
        output = harness.console(vm)
        assert "FIREMAGE_CONTROL_PROBE_FAILED" not in output and "Traceback" not in output, output
        return max([0, *map(int, re.findall(r"FIREMAGE_CONTROL_PORTS_SECURE (\d+)", output))])

    try:
        harness.action(vm, "start")
        wait_for("non-root ports denied before optional services", lambda: count() > 0)
        spec = harness.request("GET", f"/v1/vms/{vm}")["spec"]
        spec["web_terminal"] = {}
        harness.request("PUT", f"/v1/vms/{vm}", spec)
        code, output = Shell(harness, [vm, "--", "true"]).wait()
        assert code == 0, (code, output)
        spec.pop("web_terminal")
        harness.request("PUT", f"/v1/vms/{vm}", spec)
        disabled = count()
        wait_for("non-root ports denied after disable", lambda: count() > disabled)
        spec["web_terminal"] = {}
        harness.request("PUT", f"/v1/vms/{vm}", spec)
        Shell(harness, [vm, "--", "touch", "/tmp/fail-control"]).wait()
        wait_for("deliberate guest helper failure", lambda: "FIREMAGE_CONTROL_FAILED" in harness.console(vm))
        stopped = count()
        wait_for("non-root ports denied after helper failure", lambda: count() > stopped)
        assert harness.request("GET", f"/v1/vms/{vm}")["state"] == "running"
    finally:
        with contextlib.suppress(Exception):
            harness.action(vm, "stop")
    print("PASS guest control: non-root privileged vsock binds denied before enable, "
          "after disable and after helper failure; ordinary workload survives", flush=True)
