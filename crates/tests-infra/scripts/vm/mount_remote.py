"""Real remote CLI directory, TLS relay and guest vsock synchronization."""
import contextlib
import json
import os
from pathlib import Path
import signal
import subprocess

from .harness import wait_for


def verify(harness, rootfs, **vm_options):
    source = harness.mount_root / "remote"
    source.mkdir(mode=0o755)
    os.chown(source, harness.uid_base, harness.uid_base)
    (source / "input").write_text("initial\n")
    os.chown(source / "input", harness.uid_base, harness.uid_base)
    (source / "input").chmod(0o600)
    mount = harness.request("POST", "/v1/mounts", {
        "name": "remote-guest", "source": {"kind": "remote", "endpoint_id": "client"},
    })
    mount_id = mount["id"]
    env = harness.env | {"FIREMAGE_URL": harness.base, "FIREMAGE_AUTHTOKEN": harness.token,
                         "FIREMAGE_CA_CERT": str(harness.directory / "cert.pem")}
    vm, client = None, None
    log = (harness.results / "vm-remote-mount-client.log").open("wb")
    os.fchmod(log.fileno(), 0o644)
    observations = []

    def observe(phase):
        report = {"phase": phase, "client_pid": client.pid if client else None,
                  "client_exit": client.poll() if client else None}
        for name, read in {
            "mount_status": lambda: harness.request("GET", f"/v1/mounts/{mount_id}/status"),
            "vm": lambda: harness.request("GET", f"/v1/vms/{vm}")
                          if vm and phase == "failure" else None,
            "serial": lambda: (harness.data / "vms" / vm / "serial.log")
                              .read_text(errors="replace")[-16384:] if vm else None,
            "source": lambda: {name: (source / name).read_text()[:4096]
                               for name in ("input", "reply") if (source / name).is_file()},
            "client_process": lambda: Path(f"/proc/{client.pid}/status").read_text()
                              if client and client.poll() is None else None,
        }.items():
            try:
                report[name] = read()
            except Exception as error:
                report[name] = {"error": str(error)}
        observations.append(report)
        path = harness.results / "vm-remote-mount-state.json"
        path.write_text(json.dumps(observations, indent=2) + "\n")
        path.chmod(0o644)

    def connected():
        value = harness.request("GET", f"/v1/mounts/{mount_id}/status")
        return value and value["source_connected"]

    def connect():
        return subprocess.Popen([harness.binary, "mount", "connect", mount_id, source,
            "--state", harness.directory / "remote-state", "--uid", str(harness.uid_base),
            "--gid", str(harness.uid_base)], env=env, stdout=log, stderr=log)

    def stop_client():
        if client is not None and client.poll() is None:
            client.send_signal(signal.SIGINT)
            try:
                client.wait(timeout=10)
            except subprocess.TimeoutExpired:
                client.kill()
                client.wait(timeout=10)

    try:
        client = connect()
        wait_for("remote CLI source", connected)
        script = '''set -eu
[ "$(cat /workspace/input)" = initial ]
while :; do
    if ! cmp -s /workspace/input /workspace/reply; then
        cp /workspace/input /workspace/reply
    fi
    sleep 1
done
'''
        options = {"rootfs": rootfs, "kind": "persistent",
            "boot_args": "console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw",
            "userdata": 'test "$(cat /workspace/input)" = initial\n',
            "mounts": [{"mount_id": mount_id, "guest_path": "/workspace", "startup": "blocking"}]}
        options.update(vm_options)
        vm = harness.define("remote-mount", script, **options)
        assert harness.action(vm, "start", timeout=450)["state"] == "running"
        wait_for("remote guest roundtrip", lambda: (source / "reply").is_file()
                 and (source / "reply").read_text() == "initial\n")
        observe("initial-roundtrip")
        stop_client()
        wait_for("remote source disconnected", lambda: not connected())
        observe("source-disconnected")
        (source / "input").write_text("reconnected\n")
        client = connect()
        wait_for("remote source reconnect", connected)
        observe("source-reconnected")
        wait_for("remote guest sees reconnect", lambda: (source / "reply").read_text() == "reconnected\n")
        print("PASS remote mounts: CLI-to-guest initial barrier, bidirectional transfer and reconnect", flush=True)
    except BaseException:
        observe("failure")
        raise
    finally:
        if vm:
            with contextlib.suppress(Exception):
                harness.action(vm, "stop")
                harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": []})
        stop_client()
        log.close()
        with contextlib.suppress(Exception):
            harness.request("DELETE", f"/v1/mounts/{mount_id}")
    assert (source / "input").read_text() == "reconnected\n"
