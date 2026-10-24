"""Real Background admission, current-run status and frozen multi-mount lifecycle."""
from progress import case
import contextlib
import json
import os
import signal
import subprocess
import time

from .cli_shell import Shell, cli_env
from .accounts import READER, account_userdata
from .harness import wait_for, workload_ready
from .mount_background_lifecycle import verify as verify_lifecycle
from .mount_background_conflicts import verify as verify_conflicts

HELPER = "/firemage/input/firemage/firemage-guest"


def command(harness, vm, script, user="root", timeout=90):
    return Shell(harness, [vm, "--user", user, "--", "sh", "-c", script]).wait(timeout)


def status(harness, vm):
    return harness.request("GET", f"/v1/vms/{vm}/mounts/status")


def row(view, mount):
    return next(item for item in view["mounts"] if item["mount_id"] == mount)


def owned(harness, name, content):
    path = harness.mount_root / name
    path.mkdir(mode=0o755)
    for name, data in content.items():
        (path / name).write_bytes(data)
    for item in [path, *path.rglob("*")]:
        os.chown(item, harness.uid_base, harness.uid_base)
    return path


class Source:
    def __init__(self, harness, mount, path, name):
        self.log = (harness.results / f"vm-background-{name}.log").open("wb")
        self.process = subprocess.Popen([harness.binary, "mount", "connect", mount, path,
            "--state", harness.directory / f"background-{mount}-state", "--uid", str(harness.uid_base),
            "--gid", str(harness.uid_base)], env=cli_env(harness), stdout=self.log, stderr=self.log)

    def close(self):
        if self.process.poll() is None:
            self.process.send_signal(signal.SIGINT)
            try:
                self.process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait(timeout=10)
        self.log.close()


@case("Background mounts")
def verify(harness, rootfs):
    mounts, vms, clients = [], [], []
    terminal = snapshot = None
    def create(name, source, **extra):
        result = harness.request("POST", "/v1/mounts", {"name": name, "source": source, **extra})
        mounts.append(result["id"])
        return result["id"]
    try:
        healthy_path = owned(harness, "background-healthy", {"input": b"healthy\n"})
        delayed_path = owned(harness, "background-delayed", {"payload": b"d" * (512 * 1024)})
        healthy = create("background-healthy", {"kind": "local", "path": str(healthy_path)})
        delayed = create("background-delayed", {"kind": "remote", "endpoint_id": "background-client"},
            limits={"max_bytes_per_second": 65536})
        userdata = account_userdata(READER) + "printf 'BACKGROUND_USERDATA_READY\\n'\n"
        vm = harness.define("background-multi", "printf 'BACKGROUND_MAIN_READY\\n'; while :; do sleep 1; done\n",
            kind="persistent", rootfs=rootfs, userdata=userdata, web_terminal={},
            boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw",
            mounts=[{"mount_id": healthy, "guest_path": "/healthy"},
                    {"mount_id": delayed, "guest_path": "/delayed", "direction": "host-to-vm",
                     "permissions": {"uid": 1000, "gid": 1000}}])
        vms.append(vm)
        ready = workload_ready(harness, vm, "BACKGROUND_MAIN_READY")
        started = time.monotonic()
        assert harness.action(vm, "start")["state"] == "running"
        assert time.monotonic() - started < 45, "Background start waited for an absent source"
        wait_for("background userdata and main", ready)
        assert "BACKGROUND_USERDATA_READY" in harness.console(vm)
        wait_for("independent healthy binding", lambda: row(status(harness, vm), healthy)["initial"] == "complete")
        initial = status(harness, vm)
        assert initial["availability"] == "current" and initial["phase"] == "active", initial
        assert row(initial, delayed)["initial"] == "pending", initial
        code, output = command(harness, vm, f"{HELPER} mounts status /delayed --json", "reader")
        assert code == 0 and '"initial":"pending"' in output.replace(" ", ""), (code, output)
        code, output = command(harness, vm, f"{HELPER} mounts wait /delayed --timeout 1", "reader")
        assert code == 4, (code, output)
        terminal = Shell(harness, [vm, "--session", "background-peer", "--", "sh", "-c",
                                  "while :; do echo BACKGROUND_SHELL_ALIVE; sleep 1; done"])
        terminal.until("BACKGROUND_SHELL_ALIVE")
        code, output = command(harness, vm, "printf 'sibling-write\\n' > /healthy/reply")
        assert code == 0, (code, output)
        wait_for("healthy sibling outbound", lambda: (healthy_path / "reply").is_file()
                 and (healthy_path / "reply").read_text() == "sibling-write\n")
        clients.append(Source(harness, delayed, delayed_path, "delayed"))
        before = len(terminal.output)
        for _ in range(10):
            terminal.read(0.2)
        assert terminal.process.poll() is None and len(terminal.output) > before, terminal.output[-2000:]
        pending = status(harness, vm)
        assert row(pending, delayed)["initial"] == "pending", "rate-limited source did not remain pending"
        assert harness.request("GET", f"/v1/vms/{vm}")["state"] == "running"
        # Pause settles the entire set even though both attachments were Background at boot.
        assert harness.action(vm, "pause")["state"] == "paused"
        suspended = status(harness, vm)
        assert suspended["phase"] == "suspended", suspended
        snapshot = harness.request("POST", f"/v1/vms/{vm}/snapshots", {"alias": "background-current-run"})
        token = initial["run_token"]
        assert harness.action(vm, "resume")["state"] == "running"
        code, output = command(harness, vm, f"{HELPER} mounts wait /delayed --timeout 90", "reader", 100)
        assert code == 0, (code, output)
        assert row(status(harness, vm), delayed)["initial"] == "complete"
        clients[-1].close()
        wait_for("same-run Background source disconnect", lambda:
                 row(status(harness, vm), delayed)["health"] in ("disconnected", "retrying"))
        disconnected = status(harness, vm)
        assert row(disconnected, delayed)["initial"] == "complete" and disconnected["run_token"] == token
        code, output = command(harness, vm, "echo BACKGROUND_DISCONNECT_SHELL_ALIVE")
        assert code == 0 and "BACKGROUND_DISCONNECT_SHELL_ALIVE" in output, (code, output)
        clients.append(Source(harness, delayed, delayed_path, "same-run-reconnect"))
        wait_for("same-run Background source reconnect", lambda:
                 row(status(harness, vm), delayed)["health"] == "healthy")
        terminal.process.send_signal(signal.SIGTERM)
        terminal.wait()
        terminal = None
        harness.action(vm, "stop")
        restored = harness.request("POST", f"/v1/vms/{vm}/snapshots/restore", {"snapshot_id": snapshot["id"]})
        assert restored["state"] == "paused", restored
        restored_status = status(harness, vm)
        assert restored_status["run_token"] != token, restored_status
        assert all(item["initial"] == "pending" for item in restored_status["mounts"]), restored_status
        assert harness.action(vm, "resume")["state"] == "running"
        assert all(item["initial"] == "complete" for item in status(harness, vm)["mounts"])
        harness.action(vm, "stop")
        clients[-1].close()
        ready = workload_ready(harness, vm, "BACKGROUND_MAIN_READY")
        assert harness.action(vm, "start")["state"] == "running"
        wait_for("restarted Background userdata and main", ready)
        restarted = status(harness, vm)
        assert restarted["run_token"] != restored_status["run_token"]
        assert row(restarted, delayed)["initial"] == "pending", "Persistent restart borrowed old completion"
        code, output = command(harness, vm, f"{HELPER} mounts wait /delayed --timeout 1", "reader")
        assert code == 4, (code, output)
        clients.append(Source(harness, delayed, delayed_path, "persistent-restart"))
        wait_for("fresh Persistent run reconciles cached contents", lambda:
                 row(status(harness, vm), delayed)["initial"] == "complete", 90)
        harness.action(vm, "stop")
        job_flush(harness, rootfs, create, owned(harness, "background-job", {}), clients, vms)
        queued_stop(harness, rootfs, create, owned(harness, "background-queued-stop", {}), clients, vms)
        verify_lifecycle(harness, rootfs, create, owned, command, status, row, Source, clients, vms)
        verify_conflicts(harness, rootfs, create, owned, command, status, row, Source, clients, vms)
        print("PASS Background mounts: absent source boot, non-root status/wait, independent sibling/shell, "
              "rate-limited pending pause, all-mount restore/new run, delayed Job final flush, queued Stop, "
              "mixed/shared Blocking barriers, busy shared Background startup, Pending conflict convergence, "
              "failed-pause thaw and original exit code after final-flush timeout", flush=True)
    except BaseException:
        report = {}
        for vm in vms:
            try:
                report[vm] = {"vm": harness.request("GET", f"/v1/vms/{vm}"), "mounts": status(harness, vm)}
            except Exception as error:
                report[vm] = {"error": str(error)}
        (harness.results / "vm-background-state.json").write_text(json.dumps(report, indent=2) + "\n")
        raise
    finally:
        if terminal:
            with contextlib.suppress(Exception):
                terminal.process.send_signal(signal.SIGTERM)
                terminal.wait()
        for vm in vms:
            with contextlib.suppress(Exception):
                harness.action(vm, "stop")
                harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": []})
        if snapshot:
            with contextlib.suppress(Exception):
                harness.request("DELETE", f"/v1/snapshots/{snapshot['id']}")
        for client in clients:
            client.close()
        for mount in mounts:
            with contextlib.suppress(Exception):
                harness.request("DELETE", f"/v1/mounts/{mount}")


@case("Background Job final flush")
def job_flush(harness, rootfs, create, source, clients, vms):
    mount = create("background-final-job", {"kind": "remote", "endpoint_id": "background-job-client"})
    vm = harness.define("background-final-job", "printf 'job-final\\n' > /out/result; echo BACKGROUND_JOB_EXIT; exit 7\n",
        rootfs=rootfs, web_terminal={},
        boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw",
        mounts=[{"mount_id": mount, "guest_path": "/out", "direction": "vm-to-host"}])
    vms.append(vm)
    harness.action(vm, "start")
    wait_for("one-shot guest enters final drain", lambda: "BACKGROUND_JOB_EXIT" in harness.console(vm))
    clients.append(Source(harness, mount, source, "job"))
    wait_for("delayed Job final flush", lambda: (source / "result").is_file()
             and (source / "result").read_text() == "job-final\n", 120)
    harness.state(vm, "stopped", timeout=140)
    assert harness.output(vm, "exit-code") == b"7\n", harness.console(vm)
    assert "final mount synchronization did not complete" not in harness.console(vm), harness.console(vm)


@case("Background queued Stop")
def queued_stop(harness, rootfs, create, source, clients, vms):
    mount = create("background-queued-stop", {"kind": "remote", "endpoint_id": "background-stop-client"})
    vm = harness.define("background-queued-stop", "printf 'cancelled-write\\n' > /queued/result; echo BACKGROUND_QUEUED_READY; while :; do sleep 1; done\n", kind="persistent",
        rootfs=rootfs, boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw",
        mounts=[{"mount_id": mount, "guest_path": "/queued", "direction": "vm-to-host"}])
    vms.append(vm)
    harness.action(vm, "start")
    wait_for("queued mount workload", lambda: "BACKGROUND_QUEUED_READY" in harness.console(vm))
    assert row(status(harness, vm), mount)["initial"] == "pending"
    started = time.monotonic()
    assert harness.action(vm, "stop")["state"] == "stopped"
    assert time.monotonic() - started < 65, "Stop exceeded its VM-set reconciliation and cleanup budget"
    clients.append(Source(harness, mount, source, "queued-stop"))
    wait_for("late source connected after Stop", lambda: (harness.request("GET", f"/v1/mounts/{mount}/status") or {}).get("source_connected"))
    harness.action(vm, "refresh")
    assert harness.request("GET", f"/v1/vms/{vm}")["state"] == "stopped"
    wait_for("queued attachment writer cleanup", lambda: not (harness.request("GET", f"/v1/mounts/{mount}/status") or {}).get("attachments"))
    for _ in range(10):
        assert not (source / "result").exists(), "late source admitted a writer after Stop"
        assert not (harness.request("GET", f"/v1/mounts/{mount}/status") or {}).get("attachments")
        time.sleep(0.2)
