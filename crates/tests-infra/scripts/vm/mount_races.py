"""Concurrent package/index churn, shared-worker reconnect and terminal continuity."""
import contextlib
import json
import os
from pathlib import Path
import select
import shutil
import signal
import threading
import time

from .cli_shell import Shell
from .direct_mounts import descendants
from .harness import wait_for


def mount_writer(identities, expected, observations, *, proc=Path("/proc"), pidfd=None):
    """Select the bound payload, excluding Bubblewrap's same-root PID reaper."""
    if pidfd is not None:
        poll = select.poll()
        poll.register(pidfd, select.POLLIN)
        assert not poll.poll(0), "selected mount writer exited before injection"
    writers = []
    observations["candidates"], observations["omitted"] = [], 0
    for pid, identity in identities.items():
        try:
            root = proc / str(pid)
            argv = root.joinpath("cmdline").read_bytes()
            if b"--internal-mount-worker" not in argv.split(b"\0"):
                continue
            status = dict(line.split(":", 1) for line in root.joinpath("status").read_text().splitlines()
                          if ":" in line)
            start = root.joinpath("stat").read_text().rsplit(")", 1)[1].split()[19]
            actual = []
            for path in (root / "exe", root / "root/state", root / "root/source"):
                metadata = path.stat()
                actual.append((metadata.st_dev, metadata.st_ino))
            record = {"pid": pid, "start": start, "leader": status.get("Tgid", "").strip() == str(pid),
                      "argv_exact": argv == b"/worker\0--internal-mount-worker\0",
                      "executable": actual[0], "state": actual[1], "source": actual[2]}
            record["matches"] = (record["leader"] and record["argv_exact"]
                                 and start == identity and tuple(actual) == expected)
            if len(observations["candidates"]) < 8:
                observations["candidates"].append(record)
            else:
                observations["omitted"] += 1
            if record["matches"]:
                writers.append((pid, identity))
        except (FileNotFoundError, PermissionError, ValueError, IndexError):
            continue
    assert len(writers) == 1, f"confined mount writer identity is ambiguous: {observations}"
    return writers[0]


def ensure_terminal_live(shell):
    while True:
        length = len(shell.output)
        shell.read(timeout=0)
        if len(shell.output) == length:
            break
    assert shell.process.poll() is None and b"RACE_SESSION_SURVIVED" not in shell.output, "mount crash injection missed the live terminal session"


def verify(harness, rootfs):
    roots, mounts, vms = [], [], []
    writer, stop, failures, shell = None, threading.Event(), [], None
    evidence = {"stage": "setup"}
    for name in ("race-source", "race-healthy", "race-quiet"):
        root = harness.mount_root / name
        root.mkdir()
        os.chown(root, harness.uid_base, harness.uid_base)
        roots.append(root)
        mount = harness.request("POST", "/v1/mounts", {
            "name": name, "source": {"kind": "local", "path": str(root)},
            "conflict_policy": "host-wins",
            "limits": {"max_entries": 2000, "max_file_bytes": 1048576,
                       "max_total_bytes": 16777216},
        })
        mounts.append(mount["id"])
    source, healthy, quiet = roots
    outside = harness.mount_root / "race-outside"
    outside.write_bytes(b"outside remains unchanged")

    def host_churn():
        try:
            for number in range(40):
                if stop.is_set():
                    return
                stage = source / f".staging-{number}"
                stage.mkdir()
                os.chown(stage, harness.uid_base, harness.uid_base)
                for index in range(16):
                    entry = stage / f"binary-{index}"
                    entry.write_bytes(bytes([number]) * 65536)
                    os.chown(entry, harness.uid_base, harness.uid_base)
                current = source / "package"
                if current.exists():
                    shutil.rmtree(current)
                stage.rename(current)
                index = source / "index.lock"
                index.write_text(str(number))
                os.chown(index, harness.uid_base, harness.uid_base)
                index.replace(source / "index")
                time.sleep(0.05)
            marker = source / "host-finished"
            marker.write_text("complete")
            os.chown(marker, harness.uid_base, harness.uid_base)
        except BaseException as error:
            failures.append(error)

    try:
        for name in ("alpha", "beta"):
            script = f'''set -eu
printf 'RACE_READY_{name}\\n'
printf '%s' "$$" > /healthy/{name}.pid
while [ ! -f /healthy/start ]; do sleep 1; done
i=0
while [ "$i" -lt 20 ]; do
    mkdir -p /workspace/.codex/packages/{name}.staging/bin
    dd if=/dev/zero of=/workspace/.codex/packages/{name}.staging/bin/tool bs=4096 count=16 2>/dev/null
    rm -rf /workspace/{name}.package
    mv /workspace/.codex/packages/{name}.staging /workspace/{name}.package
    printf '%s' "$i" > /workspace/{name}.lock
    mv /workspace/{name}.lock /workspace/{name}.index
    printf '%s' "$i" > /healthy/{name}.tick
    i=$((i + 1))
    sleep 1
done
printf 'RACE_CHURN_DONE_{name}\\n'
while :; do
    if [ -f /healthy/request ]; then cp /healthy/request /healthy/{name}.reply; fi
    if [ -f /quiet/request ]; then cp /quiet/request /quiet/{name}.reply; fi
    sleep 1
done
'''
            vm = harness.define("mount-race-" + name, script, rootfs=rootfs,
                web_terminal={}, kind="persistent",
                boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw",
                mounts=[{"mount_id": mounts[0], "guest_path": "/workspace", "startup": "blocking"},
                        {"mount_id": mounts[1], "guest_path": "/healthy", "startup": "blocking"},
                        {"mount_id": mounts[2], "guest_path": "/quiet", "startup": "blocking"}])
            vms.append(vm)
            harness.action(vm, "start")
            wait_for(name + " race workload", lambda: "RACE_READY_" + name in harness.console(vm))
        shell = Shell(harness, [vms[0], "--", "sh", "-c",
            "echo RACE_SESSION_OPEN; sleep 20; echo RACE_SESSION_SURVIVED"])
        shell.until("RACE_SESSION_OPEN")
        for name in ("alpha", "beta"):
            wait_for(name + " workload identity", lambda name=name: (healthy / f"{name}.pid").is_file())
        original_pids = {name: (healthy / f"{name}.pid").read_text() for name in ("alpha", "beta")}
        start = healthy / "start"
        start.write_text("go")
        os.chown(start, harness.uid_base, harness.uid_base)
        writer = threading.Thread(target=host_churn)
        writer.start()
        wait_for("healthy mount advances during churn", lambda:
                 (healthy / "alpha.tick").exists() and (healthy / "beta.tick").exists())
        expected = tuple((metadata.st_dev, metadata.st_ino) for metadata in
            (Path(path).stat() for path in
             (harness.binary, harness.data / "mount-state" / mounts[0], source)))
        evidence["stage"], evidence["selection"] = "selection", {}
        pid, identity = mount_writer(descendants(harness.server.pid), expected, evidence["selection"])
        writer_fd = os.pidfd_open(pid)
        try:
            evidence["revalidation"] = {}
            assert mount_writer({pid: identity}, expected, evidence["revalidation"], pidfd=writer_fd) == (pid, identity)
            ensure_terminal_live(shell)
            evidence["stage"], evidence["session_live"] = "injection", True
            signal.pidfd_send_signal(writer_fd, signal.SIGKILL)
            poll = select.poll()
            poll.register(writer_fd, select.POLLIN)
            wait_for("pinned mount writer exits", lambda: bool(poll.poll(0)))
            evidence["stage"], evidence["writer_exited"] = "writer-exited", True
        finally:
            os.close(writer_fd)
        for vm in vms:
            row = harness.request("GET", f"/v1/vms/{vm}")
            assert row["state"] == "running", row
        wait_for("host package churn completes", lambda: (source / "host-finished").exists())
        writer.join(timeout=5)
        assert not writer.is_alive() and not failures, failures
        shell.until("RACE_SESSION_SURVIVED", timeout=35)
        code, output = shell.wait()
        shell = None
        assert code == 0, (code, output)
        for name, vm in zip(("alpha", "beta"), vms):
            wait_for(name + " churn completes", lambda vm=vm, name=name: "RACE_CHURN_DONE_" + name in harness.console(vm))
            wait_for(name + " guest changes converge", lambda name=name: (source / f"{name}.index").is_file()
                     and (source / f"{name}.index").read_text() == "19")
            def host_converged(vm=vm):
                code, output = Shell(harness, [vm, "--", "sh", "-c",
                    'set -eu; if [ ! -f /workspace/host-finished ]; then exit 0; fi; '
                    'contents=$(cat /workspace/host-finished); '
                    'if [ "$contents" = complete ]; then echo HOST_CONVERGED; fi']).wait(timeout=15)
                assert code == 0, (code, output)
                return "HOST_CONVERGED" in output.splitlines()

            wait_for(name + " host changes converge", host_converged)
            assert harness.request("GET", f"/v1/vms/{vm}")["state"] == "running"
        for sibling in (healthy, quiet):
            request = sibling / "request"
            request.write_text("after reconnect")
            os.chown(request, harness.uid_base, harness.uid_base)
            for name in ("alpha", "beta"):
                wait_for(name + " healthy sibling remains connected", lambda name=name, sibling=sibling:
                         (sibling / f"{name}.reply").is_file()
                         and (sibling / f"{name}.reply").read_text() == "after reconnect")
                assert (healthy / f"{name}.pid").read_text() == original_pids[name]
        assert outside.read_bytes() == b"outside remains unchanged"
        evidence["stage"] = "complete"
        print("PASS mount races: package/index churn, shared-worker reconnect, accepted guest changes, healthy sibling mounts and terminal continuity", flush=True)
    except BaseException as error:
        evidence["error"] = f"{type(error).__name__}: {error}"[:512]
        raise
    finally:
        print("mount race writer evidence: " + json.dumps(evidence, sort_keys=True), flush=True)
        stop.set()
        if writer is not None:
            writer.join(timeout=10)
        if shell is not None:
            with contextlib.suppress(ProcessLookupError):
                shell.process.terminate()
            with contextlib.suppress(Exception):
                shell.wait(timeout=10)
        for vm in vms:
            with contextlib.suppress(Exception):
                harness.action(vm, "stop")
                harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": []})
        for mount in mounts:
            with contextlib.suppress(Exception):
                harness.request("DELETE", f"/v1/mounts/{mount}")
