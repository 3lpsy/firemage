"""`firemage vm shell` against a real managed OCI guest, driven through a local PTY."""
import contextlib
import fcntl
import json
import os
import re
import select
import signal
import struct
import subprocess
import termios
import time

from .harness import wait_for


DETACH = "\x10\x11"  # ctrl-p,ctrl-q
INTERRUPT = "\x03"
SEND_INTERRUPT = "\x10\x03"
INTERRUPT_TRAP = "trap 'echo INTERRUPTED; exit 23' INT; echo INTERRUPT-READY; while :; do sleep 1; done"
TICKER = "echo PID=$$; while :; do date +TICK-%s; sleep 1; done"


def cli_env(harness):
    return dict(harness.env, FIREMAGE_URL=harness.base, FIREMAGE_AUTHTOKEN=harness.token,
                FIREMAGE_CA_CERT=str(harness.directory / "cert.pem"))


class Shell:
    """One CLI run on a fresh PTY; the CLI's stdin/stdout/stderr are the slave side."""

    def __init__(self, harness, args, rows=24, cols=80, stdin=None, verb="shell"):
        self.master, self.slave = os.openpty()
        self.resize(rows, cols)
        self.before = termios.tcgetattr(self.slave)
        self.process = subprocess.Popen([harness.binary, "vm", verb, *args], env=cli_env(harness),
                                        stdin=self.slave if stdin is None else stdin,
                                        stdout=self.slave, stderr=self.slave, start_new_session=True)
        self.output = b""

    def resize(self, rows, cols):
        fcntl.ioctl(self.master, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))

    def read(self, timeout=0.2):
        ready, _, _ = select.select([self.master], [], [], timeout)
        if ready:
            try:
                self.output += os.read(self.master, 65536)
            except OSError:
                pass

    def until(self, text, timeout=30):
        deadline = time.monotonic() + timeout
        while text.encode() not in self.output:
            assert time.monotonic() < deadline, (text, self.output[-2000:])
            self.read()
        return self.output.decode(errors="replace")

    def write(self, text):
        os.write(self.master, text.encode())

    def paste(self, data, until, timeout=120):
        """Writes `data` while reading slowly, so output backs up while input is still pending."""
        os.set_blocking(self.master, False)
        deadline = time.monotonic() + timeout
        sent = 0
        while until.encode() not in self.output:
            assert time.monotonic() < deadline, ("paste stalled", sent, self.output[-2000:])
            writable = [self.master] if sent < len(data) else []
            readable, writable, _ = select.select([self.master], writable, [], 0.2)
            if writable:
                with contextlib.suppress(BlockingIOError):
                    sent += os.write(self.master, data[sent:sent + 4096])
            if readable:
                time.sleep(0.005)
                with contextlib.suppress(BlockingIOError, OSError):
                    self.output += os.read(self.master, 4096)
        os.set_blocking(self.master, True)

    def wait(self, timeout=60):
        deadline = time.monotonic() + timeout
        while self.process.poll() is None:
            assert time.monotonic() < deadline, ("the CLI did not exit", self.output[-2000:])
            self.read()
        # The PTY can still hold more than one read's worth of the CLI's last output.
        while True:
            before = len(self.output)
            self.read()
            if len(self.output) == before:
                break
        after = termios.tcgetattr(self.slave)
        os.close(self.slave)
        os.close(self.master)
        assert after == self.before, "vm shell left the terminal modified"
        return self.process.returncode, self.output.decode(errors="replace")


def verify(harness, rootfs):
    script = """set -eu
printf 'FIREMAGE_CLI_SHELL_READY\\n'
while [ ! -f /firemage/output/finish ]; do sleep 1; done
"""
    vm = harness.define("oci-cli-shell", script, rootfs=rootfs, web_terminal={},
        boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw", kind="persistent")
    harness.action(vm, "start")
    wait_for("CLI shell workload", lambda: "FIREMAGE_CLI_SHELL_READY" in harness.console(vm))

    # The guest helper may still be starting; retry the first session until it answers.
    def first():
        code, output = Shell(harness, [vm, "--", "tty"]).wait()
        return (code, output) if code != 255 else None
    code, output = wait_for("first CLI shell", first, timeout=30)
    assert code == 0 and "/dev/pts/" in output, (code, output)

    shell = Shell(harness, [vm], rows=40, cols=100)
    shell.write("stty size\r")
    shell.until("40 100")
    shell.resize(33, 77)
    shell.process.send_signal(signal.SIGWINCH)
    shell.write("stty size\r")
    shell.until("33 77")
    shell.write("exit 5\r")
    code, output = shell.wait()
    assert code == 5, (code, output)

    code, output = Shell(harness, [vm, "--user", "nobody", "--", "id", "-u"]).wait()
    if code != 0 or "65534" not in output:
        probe = "ls -ld / /bin /bin/busybox /usr /usr/bin /usr/bin/id; grep nobody /etc/passwd; env"
        _, listing = Shell(harness, [vm, "--", "sh", "-c", probe]).wait()
        raise AssertionError((code, output, listing))
    code, output = Shell(harness, [vm, "--user", "nobody", "--", "sh", "-c",
        "test ! -r /run/firemage-control/ready && test ! -w /run/firemage-control && echo CONTROL_PRIVATE"]).wait()
    assert code == 0 and "CONTROL_PRIVATE" in output, (code, output)
    code, output = Shell(harness, [vm, "--", "sh", "-c", "exit 7"]).wait()
    assert code == 7, (code, output)
    code, output = Shell(harness, [vm, "--", "sh", "-c", "kill -TERM $$"]).wait()
    assert code == 128 + signal.SIGTERM, (code, output)
    code, output = Shell(harness, [vm, "--user", "no-such-user", "--", "true"]).wait()
    assert code == 255 and "unknown guest user" in output, (code, output)

    # Typed Ctrl+C reaches ephemeral shells, which have no persistent session to detach.
    shell = Shell(harness, [vm, "--", "sh", "-c", INTERRUPT_TRAP])
    shell.until("INTERRUPT-READY")
    shell.write(INTERRUPT)
    code, output = shell.wait()
    assert code == 23 and "INTERRUPTED" in output, (code, output)

    # kill -INT from outside restores the terminal and reports 128 + SIGINT.
    shell = Shell(harness, [vm, "--", "sh", "-c", "printf 'sleep-%s\\n' ready; exec sleep 60"])
    shell.until("sleep-ready")
    shell.process.send_signal(signal.SIGINT)
    code, output = shell.wait()
    assert code == 128 + signal.SIGINT, (code, output)

    # CORE-044: a 1 MiB paste into a program that reads nothing for 12 s, longer than any
    # write used to wait, and then echoes it back arrives whole while output drains slowly.
    echo = ("stty raw -echo; echo PASTE-READY; sleep 12; head -c 1048576; "
            "echo; echo PASTE-END")
    shell = Shell(harness, [vm, "--", "sh", "-c", echo])
    shell.until("PASTE-READY")
    shell.paste(b"y" * 1048576, "PASTE-END")
    code, output = shell.wait()
    assert code == 0 and output.count("y") == 1048576, (code, output.count("y"), output[-400:])

    with open(os.devnull, "rb") as devnull:
        code, output = Shell(harness, [vm, "--", "true"], stdin=devnull).wait()
    assert code == 255 and "interactive terminal" in output, (code, output)

    harness.action(vm, "stop")
    harness.state(vm, "stopped")
    print("PASS CLI shell: PTY, resize, remote exit codes, signal status, --user, unknown user, "
          "typed Ctrl+C forwarding, SIGINT restore, 1 MiB paste echoed, non-TTY stdin refusal, terminal settings restored",
          flush=True)
    from .guest_control import verify as verify_control
    verify_control(harness)
    verify_live_terminal(harness, rootfs, script)
    verify_sessions(harness, rootfs, script)
    verify_session_freezer(harness, rootfs, script)


def cli(harness, *args):
    return subprocess.run([harness.binary, *args], env=cli_env(harness), capture_output=True,
                          text=True, timeout=60)


def sessions(harness, vm):
    result = cli(harness, "vm", "session", "list", vm)
    assert result.returncode == 0, result.stderr
    return {entry["name"]: entry for entry in json.loads(result.stdout)}


def ticks(output):
    return [int(value) for value in re.findall(r"TICK-(\d+)", output)]


def attach(harness, vm, name, *extra):
    shell = Shell(harness, [vm, "--session", name, *extra])
    shell.until("TICK-")
    return shell


def detach(shell, name, keys=DETACH):
    shell.write(keys)
    code, output = shell.wait()
    assert code == 0 and f"[detached from {name}]" in output, (code, output)
    assert "reattach with `firemage vm shell" in output, output
    return output


def until_tick(shell, above, timeout=30):
    deadline = time.monotonic() + timeout
    while max(ticks(shell.output.decode(errors="replace")), default=0) <= above:
        assert time.monotonic() < deadline, ("no tick above", above, shell.output[-2000:])
        shell.read()


def reattach_sees_new_ticks(harness, vm, after):
    shell = attach(harness, vm, "work")
    until_tick(shell, after)
    output = detach(shell, "work")
    assert ticks(output) and min(ticks(output)) <= after, "reattach did not replay earlier output"
    return max(ticks(output))


def verify_sessions(harness, rootfs, script):
    vm = harness.define("oci-cli-sessions", script, rootfs=rootfs,
        web_terminal={"max_sessions": 3},
        boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw", kind="persistent")
    snapshot = None
    try:
        harness.action(vm, "start")
        wait_for("sessions workload", lambda: "FIREMAGE_CLI_SHELL_READY" in harness.console(vm))
        wait_for("guest helper", lambda: cli(harness, "vm", "session", "list", vm).returncode == 0,
                 timeout=30)
        shell = attach(harness, vm, "work", "--", "sh", "-c", TICKER)
        pid = int(re.search(r"PID=(\d+)", shell.until("PID=")).group(1))
        last = max(ticks(detach(shell, "work", INTERRUPT)))
        listed = sessions(harness, vm)["work"]
        assert listed["state"] == "running" and not listed["attached"], listed
        assert listed["program"] == "sh" and "TICK" not in json.dumps(listed), listed

        # The escape and forward override deliver SIGINT to the guest process.
        for name, flags, keys in [("escaped", [], SEND_INTERRUPT),
                                  ("forwarded", ["--interrupt", "forward"], INTERRUPT)]:
            interruptible = Shell(harness, [vm, name, *flags, "--", "sh", "-c", INTERRUPT_TRAP])
            interruptible.until("INTERRUPT-READY")
            interruptible.write(keys)
            code, output = interruptible.wait()
            assert code == 23 and "INTERRUPTED" in output, (code, output)
            wait_for("interrupted session removed", lambda: name not in sessions(harness, vm))

        # Output written while detached is replayed; --user on an existing session is ignored.
        time.sleep(3)
        shell = Shell(harness, [vm, "--session", "work", "--user", "nobody"])
        shell.until("already exists")
        until_tick(shell, last + 3)
        assert min(ticks(shell.output.decode(errors="replace"))) <= last, "no replay"
        # The newest attach wins; the first client exits 255 with the reattach hint.
        other = attach(harness, vm, "work")
        code, output = shell.wait()
        assert code == 255 and "taken over" in output and "--session work" in output, (code, output)
        other.process.send_signal(signal.SIGTERM)
        code, output = other.wait()
        assert code == 128 + signal.SIGTERM and "[detached from work]" in output, (code, output)
        last = max(ticks(output))

        # A plain pause and resume keeps the helper reachable and the session running.
        harness.action(vm, "pause")
        harness.action(vm, "resume")
        wait_for("guest helper after resume",
                 lambda: cli(harness, "vm", "session", "list", vm).returncode == 0, timeout=20)
        last = reattach_sees_new_ticks(harness, vm, last)

        harness.action(vm, "pause")
        snapshot = harness.request("POST", f"/v1/vms/{vm}/snapshots", {"alias": "sessions-checkpoint"})
        harness.action(vm, "stop")
        harness.state(vm, "stopped")
        restored = harness.request("POST", f"/v1/vms/{vm}/snapshots/restore", {"snapshot_id": snapshot["id"]})
        assert restored["state"] == "paused", restored
        harness.action(vm, "resume")
        assert sessions(harness, vm)["work"]["state"] == "running"
        reattach_sees_new_ticks(harness, vm, last)

        # Output far past the scrollback reaches a steady reader whole: the program is slowed
        # down instead of the client being detached.
        flood = "head -c 4194304 /dev/zero | tr '\\0' x; echo; echo FLOOD-END"
        code, output = Shell(harness, [vm, "--session", "flood", "--", "sh", "-c", flood]).wait(120)
        runs = [match.span() for match in re.finditer(r"x+", output)]
        received = sum(end - start for start, end in runs if end - start >= 64)
        breaks = [repr(output[end:end + 40]) for _, end in runs[:8]]
        assert code == 0 and received == 4194304 and "FLOOD-END" in output, (code, received, breaks)

        # The detach keys still work behind a paste the program never reads.
        stuck = "stty raw -echo; echo STUCK-READY; sleep 600"
        shell = Shell(harness, [vm, "--session", "stuck", "--", "sh", "-c", stuck])
        shell.until("STUCK-READY")
        os.set_blocking(shell.master, False)
        data, sent, deadline = b"z" * 524288, 0, time.monotonic() + 30
        while sent < len(data):
            assert time.monotonic() < deadline, ("stuck paste not read ahead", sent)
            with contextlib.suppress(BlockingIOError):
                sent += os.write(shell.master, data[sent:sent + 4096])
            shell.read(0.01)
        os.set_blocking(shell.master, True)
        started = time.monotonic()
        detach(shell, "stuck", INTERRUPT)
        assert time.monotonic() - started < 20, "detach waited for the paste"
        assert cli(harness, "vm", "session", "kill", vm, "stuck").returncode == 0

        # Three sessions fill max_sessions; an ephemeral shell then names the way out.
        for name in ("a", "b"):
            detach(attach(harness, vm, name, "--", "sh", "-c", TICKER), name)
        code, output = Shell(harness, [vm, "--", "true"]).wait()
        assert code == 255 and "vm session kill" in output, (code, output)
        for name in ("a", "b", "work"):
            result = cli(harness, "vm", "session", "kill", vm, name)
            assert result.returncode == 0, result.stderr
        wait_for("killed sessions removed", lambda: not sessions(harness, vm), timeout=30)
        check = (f"kill -0 {pid} 2>/dev/null && echo LEADER-ALIVE; "
                 "for f in /proc/[0-9]*/stat; do read -r line < \"$f\"; "
                 "case \"${line##*) }\" in Z*) echo ZOMBIE;; esac; done; echo CHECKED")
        code, output = Shell(harness, [vm, "--", "sh", "-c", check]).wait()
        assert code == 0 and "CHECKED" in output, (code, output)
        assert "LEADER-ALIVE" not in output and "ZOMBIE" not in output, output
        result = cli(harness, "vm", "session", "kill", vm, "main")
        assert result.returncode != 0 and "vm stop" in result.stderr, result.stderr
    finally:
        if snapshot:
            with contextlib.suppress(Exception):
                harness.request("DELETE", f"/v1/snapshots/{snapshot['id']}")
        with contextlib.suppress(Exception):
            harness.action(vm, "stop")
    print("PASS CLI sessions: Ctrl+C and detach keys, interrupt escape and forward mode, replay, "
          "takeover, SIGTERM detaches, pause/resume, "
          "snapshot restore, 4 MiB flood, detach behind a stalled paste, session limit, kill without zombies, main refused",
          flush=True)


def verify_session_freezer(harness, rootfs, script):
    """Sessions opened before the first mount still belong to its workload freezer."""
    source = harness.mount_root / "sessions"
    source.mkdir(mode=0o755)
    os.chown(source, harness.uid_base, harness.uid_base)
    mount = harness.request("POST", "/v1/mounts", {
        "name": "session-freezer", "source": {"kind": "local", "path": str(source)},
        "conflict_policy": "host-wins",
        "limits": {"max_entries": 1000, "max_file_bytes": 1048576,
                   "max_total_bytes": 8388608},
    })
    vm = harness.define("oci-cli-session-mounts", script, rootfs=rootfs, web_terminal={},
        boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw", kind="persistent",
        mounts=[])
    snapshot = None
    try:
        harness.action(vm, "start")
        wait_for("mounted workload", lambda: "FIREMAGE_CLI_SHELL_READY" in harness.console(vm))
        writer = ("mkdir -p /workspace; cat /proc/self/cgroup; "
                  "while :; do date +TICK-%s | tee /workspace/agent.tick; sleep 0.2; done")

        def started():
            shell = Shell(harness, [vm, "--session", "agent", "--", "sh", "-c", writer])
            shell.until("TICK-", timeout=10)
            return shell
        shell = wait_for("session after initial sync", lambda: _attempt(started), timeout=60)
        assert "firemage-workload/sessions" in shell.output.decode(errors="replace"), shell.output
        detach(shell, "agent")
        ephemeral = Shell(harness, [vm, "--", "sh", "-c", writer])
        ephemeral.until("TICK-")
        assert "firemage-workload/sessions" in ephemeral.output.decode(errors="replace"), ephemeral.output
        harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": [
            {"mount_id": mount["id"], "guest_path": "/workspace"}]})
        wait_for("preexisting session file reaches first mount", lambda: (source / "agent.tick").exists())
        ephemeral.process.send_signal(signal.SIGINT)
        ephemeral.wait()
        harness.action(vm, "pause")
        snapshot = harness.request("POST", f"/v1/vms/{vm}/snapshots", {"alias": "session-freezer"})
        harness.action(vm, "resume")
        assert sessions(harness, vm)["agent"]["state"] == "running"
    finally:
        if snapshot:
            with contextlib.suppress(Exception):
                harness.request("DELETE", f"/v1/snapshots/{snapshot['id']}")
        with contextlib.suppress(Exception):
            harness.action(vm, "stop")
            harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": []})
        with contextlib.suppress(Exception):
            harness.request("DELETE", f"/v1/mounts/{mount['id']}")
    print("PASS CLI sessions with mounts: sessions join the freezer group and capture completes",
          flush=True)


def _attempt(start):
    # The helper refuses sessions until initial sync; a refused attempt exits 255.
    with contextlib.suppress(AssertionError):
        return start()
    return None


def verify_live_terminal(harness, rootfs, script):
    vm = harness.define("oci-cli-live-terminal", script, rootfs=rootfs,
        boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw", kind="persistent",
        guest_agent=True)
    try:
        harness.action(vm, "start")
        wait_for("terminal-disabled ordinary workload", lambda: "FIREMAGE_CLI_SHELL_READY" in harness.console(vm))
        spec = harness.request("GET", f"/v1/vms/{vm}")["spec"]
        spec["web_terminal"] = {}
        harness.request("PUT", f"/v1/vms/{vm}", spec)
        named = attach(harness, vm, "live", "--", "sh", "-c", TICKER)
        detach(named, "live")
        ephemeral = Shell(harness, [vm, "--", "sh", "-c", TICKER])
        ephemeral.until("TICK-")
        spec.pop("web_terminal")
        harness.request("PUT", f"/v1/vms/{vm}", spec)
        code, output = ephemeral.wait(timeout=20)
        assert code != 0, (code, output)
        assert harness.request("GET", f"/v1/vms/{vm}")["state"] == "running"
        spec["web_terminal"] = {}
        harness.request("PUT", f"/v1/vms/{vm}", spec)
        assert sessions(harness, vm) == {}, "reenabling revived a cancelled session"
        code, output = Shell(harness, [vm, "--", "echo", "LIVE_TERMINAL_AGAIN"]).wait()
        assert code == 0 and "LIVE_TERMINAL_AGAIN" in output, (code, output)
    finally:
        with contextlib.suppress(Exception):
            harness.action(vm, "stop")
    print("PASS live terminal: enable after agent-enabled boot, named and ephemeral revocation, "
          "reenable with no old sessions", flush=True)
