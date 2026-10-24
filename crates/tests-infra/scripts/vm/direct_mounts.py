"""Direct foreground mount synchronization, interruption and supervisor-loss recovery."""
import contextlib
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess

from .harness import wait_for
from .security import cleanup_cgroup, socket_process


def process_identity(pid):
    try:
        return Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[19]
    except FileNotFoundError:
        return None


def descendants(pid):
    found, pending = {}, [pid]
    while pending:
        current = pending.pop()
        for task in Path(f"/proc/{current}/task").glob("*"):
            with contextlib.suppress(FileNotFoundError):
                for child in map(int, (task / "children").read_text().split()):
                    identity = process_identity(child)
                    if identity is not None and child not in found:
                        found[child] = identity
                        pending.append(child)
    return found


def verify(harness):
    data = harness.directory / "direct-mount-data"
    source = harness.mount_root / "direct"
    source.mkdir()
    os.chown(source, harness.uid_base, harness.uid_base)
    group = harness.cgroup_parent + "-direct"
    env = dict(harness.env)
    env["FIREMAGE_MOUNT_POLICY"] = (
        f'roots = [{{path = "{source}", uid = {harness.uid_base}, gid = {harness.uid_base}}}]\n')
    prefix = [str(harness.binary), "direct", "-d", str(data)]
    process, vm, owned = None, None, {}
    logs = []

    def command(*args):
        result = subprocess.run(prefix + list(map(str, args)), env=env,
            capture_output=True, text=True, timeout=120)
        assert result.returncode == 0, f"direct {args}: {result.stdout}{result.stderr}"
        return json.loads(result.stdout) if result.stdout.strip().startswith(("{", "[")) else None

    def publish(name, text):
        staged = harness.directory / ("direct-staged-" + name)
        staged.write_text(text)
        os.chown(staged, harness.uid_base, harness.uid_base)
        staged.chmod(0o600)
        staged.replace(source / name)

    def gone(identities):
        return all(process_identity(pid) != identity for pid, identity in identities.items())

    def start(label):
        nonlocal process
        publish("input", label + "\n")
        log = (harness.results / f"direct-mount-{label}.log").open("wb")
        os.fchmod(log.fileno(), 0o644)
        logs.append(log)
        process = subprocess.Popen(prefix + ["vm", "start", vm], env=env, stdout=log, stderr=log)
        def replied():
            assert process.poll() is None, f"direct foreground exited; inspect direct-mount-{label}.log"
            reply = source / "reply"
            return reply.is_file() and reply.read_text() == label + "\n"
        wait_for("direct mounted workload " + label, replied)
        children = descendants(process.pid)
        vmm = [socket_process(path) for path in (data / "sockets").glob("*.sock")]
        assert len(vmm) == 1 and vmm[0] in children, "direct VMM identity missing"
        assert any(b"--internal-mount-worker" in Path(f"/proc/{pid}/cmdline").read_bytes()
                   for pid in children), "direct mount worker missing"
        owned.update(children)
        return children

    def interrupt(children):
        process.send_signal(signal.SIGINT)
        assert process.wait(timeout=120) == 130, "direct foreground did not report interruption"
        wait_for("direct worker and VMM cleanup", lambda: gone(children))
        assert not (Path("/sys/fs/cgroup") / group / vm).exists(), "direct VM cgroup survived"

    try:
        command("--jailer-uid-base", harness.uid_base, "--jailer-uid-count", harness.uid_count,
                "--jailer-cgroup-parent", group, "--local-asset-roots", harness.directory, "init")
        env.pop("FIREMAGE_MOUNT_POLICY")
        command("kernel", "upload", harness.kernel_dir / "kernel", "--alias", "direct-linux")
        definition = harness.directory / "direct-mount.toml"
        definition.write_text(f'name = "direct-sync"\n[source]\nkind = "local"\npath = {json.dumps(str(source))}\n')
        mount = command("mount", "create", "--file", definition)
        publish("seed", "ready\n")
        script = '''set -eu
[ "$(cat /workspace/seed)" = ready ]
while :; do
    if ! cmp -s /workspace/input /workspace/reply; then
        cp /workspace/input /workspace/reply
    fi
    sleep 1
done
'''
        userdata = 'test "$(cat /workspace/seed)" = ready\n'
        config = harness.directory / "direct-mounted-vm.toml"
        config.write_text('version = 1\nkernel_alias = "direct-linux"\n'
            'mounts = [{name = "direct-sync", guest_path = "/workspace", startup = "blocking"}]\n[vm]\n'
            'name = "direct-mounted"\nkind = "persistent"\nmount_init = "managed-v1"\n'
            'security = {mode = "jailed"}\nmemory_mib = 128\n'
            'boot_args = "console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw init=/init"\n'
            f'rootfs = {{kind = "local", path = {json.dumps(str(harness.rootfs))}}}\n'
            f'userdata = {json.dumps(userdata)}\n'
            f'files = [{{path = "run.sh", content = {json.dumps(script)}}}]\n')
        vm = command("vm", "import", "--file", config)["id"]
        first = start("initial")
        publish("input", "active-update\n")
        wait_for("direct active bidirectional roundtrip", lambda: (source / "reply").read_text() == "active-update\n")
        interrupt(first)
        assert command("vm", "get", vm)["state"] == "stopped"
        second = start("before-crash")
        process.kill()
        process.wait(timeout=10)
        recovered = command("vm", "get", vm)
        assert recovered["state"] in ("failed", "stopped"), recovered
        wait_for("orphaned direct worker and VMM cleanup", lambda: gone(second))
        third = start("reopened")
        interrupt(third)
        command("vm", "delete", vm)
        vm = None
        command("mount", "delete", mount["id"])
        command("dispose", "--yes")
        assert not data.exists(), "direct disposal left private state"
        assert (source / "seed").read_text() == "ready\n"
        assert (source / "input").read_text() == (source / "reply").read_text() == "reopened\n"
        print("PASS direct mounts: persisted policy, startup barrier, bidirectional sync, SIGINT cleanup, supervisor-loss recovery and source preservation", flush=True)
    finally:
        if process is not None and process.poll() is None:
            process.send_signal(signal.SIGINT)
            try:
                process.wait(timeout=120)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=10)
        if vm:
            with contextlib.suppress(Exception):
                command("vm", "stop", vm)
        for pid, identity in owned.items():
            if process_identity(pid) == identity:
                with contextlib.suppress(ProcessLookupError):
                    os.kill(pid, signal.SIGKILL)
        for path in data.glob("vms/**/*.log"):
            name = "direct-mount-" + "-".join(path.relative_to(data / "vms").parts)
            destination = harness.results / name
            shutil.copyfile(path, destination)
            destination.chmod(0o644)
        for log in logs:
            log.close()
        cleanup_cgroup(group)
