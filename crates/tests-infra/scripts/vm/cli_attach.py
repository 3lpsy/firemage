"""`firemage vm attach` against real managed OCI guests whose workload runs with `tty = true`."""
import contextlib
import os
import re

from .cli_shell import DETACH, INTERRUPT, Shell, cli, sessions
from .harness import wait_for


BOOT = "console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw"
HELPER = "/firemage/input/firemage/firemage-guest"


def kill_terminal_helper_command():
    """Kill one service process, excluding the workload and main PTY wrappers."""
    return ("matches=0; helper_pid=; for p in /proc/[0-9]*; do "
            "case \"$({ tr '\\0' ' ' < \"$p/cmdline\"; } 2>/dev/null)\" in "
            f"'{HELPER} ' | '{HELPER} --control /firemage/input/firemage/control.json ') "
            "helper_pid=${p#/proc/}; matches=$((matches+1));; esac; done; "
            '[ "$matches" -eq 1 ] || { echo "expected one terminal helper, found $matches" >&2; exit 77; }; '
            'kill "$helper_pid" || exit 77')


def attach(harness, vm, rows=24, cols=80, marker=None):
    shell = Shell(harness, [vm], rows=rows, cols=cols, verb="attach")
    if marker:
        shell.until(marker)
    return shell


def run(shell, command, marker, timeout=30):
    """Types `command` into the main shell and waits for `marker` in its output."""
    shell.write(command + "\r")
    return shell.until(marker, timeout)


def detach(shell, keys=DETACH):
    shell.write(keys)
    code, output = shell.wait()
    assert code == 0 and "[detached from the main process]" in output, (code, output)
    assert "reattach with `firemage vm attach" in output, output
    return output


def main_listed(harness, vm):
    result = cli(harness, "vm", "session", "list", vm)
    return result.returncode == 0 and "main" in sessions(harness, vm)


def ready(harness, vm):
    """Waits for `main`, then for its shell to answer."""
    wait_for("main session", lambda: main_listed(harness, vm), timeout=60)
    shell = attach(harness, vm, rows=40, cols=100)
    run(shell, "echo READY-$((20+22))", "READY-42")
    return shell


def verify(harness, rootfs):
    refuse_without_tty(harness, rootfs)
    verify_persistent(harness, rootfs)
    verify_job(harness, rootfs)
    verify_mounted(harness, rootfs)


def refuse_without_tty(harness, rootfs):
    vm = harness.define("oci-attach-plain", "exit 0", rootfs=rootfs, web_terminal={},
                        boot_args=BOOT, kind="persistent")
    code, output = Shell(harness, [vm], verb="attach").wait()
    assert code == 255 and "no terminal" in output and "vm logs" in output, (code, output)
    print("PASS CLI attach: a VM without workload.tty points at vm logs", flush=True)


def verify_persistent(harness, rootfs):
    # The image command runs this script; the wrap needs no command override.
    script = "echo MAIN-STARTING; exec /bin/sh -i\n"
    vm = harness.define("oci-attach", script, rootfs=rootfs, web_terminal={}, boot_args=BOOT,
                        kind="persistent", workload={"tty": True})
    snapshot = None
    try:
        harness.action(vm, "start")
        shell = ready(harness, vm)
        run(shell, "stty size", "40 100")
        run(shell, "tty", "/dev/pts/")
        run(shell, "case $TERM in linux|'') echo TERM-BAD;; *) echo TERM-OK;; esac", "TERM-OK")
        run(shell, "sleep 60 & jobs > /tmp/jobs; echo JOBS=$(wc -l < /tmp/jobs)", "JOBS=1")
        run(shell, "echo SERIAL-$((6*7))", "SERIAL-42")
        output = detach(shell, INTERRUPT)
        assert "Ctrl+C detaches" in output and f"firemage vm stop {vm}" in output, output
        wait_for("serial copy", lambda: "SERIAL-42" in harness.console(vm), timeout=30)
        listed = sessions(harness, vm)["main"]
        assert listed["state"] == "running" and not listed["attached"], listed

        # Reattach replays; the newest attach takes over; kill and --session main are refused.
        first = attach(harness, vm, marker="SERIAL-42")
        second = attach(harness, vm, marker="SERIAL-42")
        code, output = first.wait()
        assert code == 255 and "taken over" in output and "vm attach" in output, (code, output)
        detach(second)
        result = cli(harness, "vm", "session", "kill", vm, "main")
        assert result.returncode != 0 and "vm stop" in result.stderr, result.stderr
        code, output = Shell(harness, [vm, "--session", "main"]).wait()
        assert code == 255 and "reserved" in output, (code, output)

        # A 1 MiB paste reaches the main process whole.
        shell = attach(harness, vm, marker="SERIAL-42")
        run(shell, "stty raw -echo; echo PASTE-$((1+1)); echo COUNT-$(($(head -c 1048576 | wc -c)+0)); stty sane",
            "PASTE-2")
        shell.paste(b"y" * 1048576, "COUNT-1048576")
        detach(shell)

        # Detached, the program never waits on the console: 50 MiB finishes quickly and the
        # serial copy notes what it dropped.
        # The marker's echoed command line (`FLOOD-$((50+50))`) returns before the flood starts,
        # so the detach happens first; the serial wait below bounds how long the flood takes.
        shell = attach(harness, vm, marker="SERIAL-42")
        run(shell, "sleep 2; head -c 52428800 /dev/zero | tr '\\0' x; echo; echo FLOOD-$((50+50))",
            "FLOOD-$((50+50))")
        detach(shell)
        wait_for("flood end in serial", lambda: "FLOOD-100" in harness.console(vm), timeout=120)
        assert "[firemage] serial output truncated" in harness.console(vm)
        shell = attach(harness, vm, marker="FLOOD-100")
        run(shell, "echo AFTER-$((1+1))", "AFTER-2", timeout=10)
        detach(shell)

        # Pause and resume, then a snapshot round trip, keep main attachable.
        harness.action(vm, "pause")
        harness.action(vm, "resume")
        wait_for("main after resume", lambda: main_listed(harness, vm), timeout=20)
        shell = attach(harness, vm, marker="AFTER-2")
        run(shell, "echo RESUMED-$((3*3))", "RESUMED-9")
        detach(shell)
        harness.action(vm, "pause")
        snapshot = harness.request("POST", f"/v1/vms/{vm}/snapshots", {"alias": "attach-checkpoint"})
        harness.action(vm, "stop")
        harness.state(vm, "stopped")
        restored = harness.request("POST", f"/v1/vms/{vm}/snapshots/restore",
                                   {"snapshot_id": snapshot["id"]})
        assert restored["state"] == "paused", restored
        harness.action(vm, "resume")
        wait_for("main after restore", lambda: main_listed(harness, vm), timeout=20)
        shell = attach(harness, vm, marker="RESUMED-9")
        run(shell, "echo RESTORED-$((4*4))", "RESTORED-16")

        # Without the helper, main keeps running and its output still reaches the console.
        kill = (kill_terminal_helper_command() +
                "; i=0; while [ $i -lt 20 ]; do echo HELPERLESS-$i; i=$((i+1)); sleep 0.2; done")
        shell.write(kill + "\r")
        code, output = shell.wait()
        assert code == 255 and "connection lost" in output, (code, output)
        wait_for("fallback output", lambda: "HELPERLESS-19" in harness.console(vm), timeout=60)
    finally:
        if snapshot:
            with contextlib.suppress(Exception):
                harness.request("DELETE", f"/v1/snapshots/{snapshot['id']}")
        with contextlib.suppress(Exception):
            harness.action(vm, "stop")
    print("PASS CLI attach: PTY size, tty, TERM, job control, Ctrl+C detach and replay, serial copy, "
          "takeover, kill and --session main refused, 1 MiB paste, 50 MiB detached flood, "
          "pause/resume, snapshot restore, console fallback without the helper", flush=True)


def verify_job(harness, rootfs):
    vm = harness.define("oci-attach-job", "echo done-$((2+3)); exit 5\n", rootfs=rootfs,
                        web_terminal={}, boot_args=BOOT, kind="job", workload={"tty": True})
    harness.action(vm, "start")
    harness.state(vm, "stopped")
    assert harness.output(vm, "exit-code") == b"5\n", harness.console(vm)
    console = harness.console(vm)
    assert "done-5" in console, console[-2000:]
    # The Job's last output precedes init's exit line: the helper answered `Done` after it.
    assert console.index("done-5") < console.index("exited with status 5"), console[-2000:]
    print("PASS CLI attach: a TTY Job keeps its exit code and last output", flush=True)

    # A 6 KB argv still registers (only the program crosses), and ~900 KB of output far past the
    # serial rate still ends with its tail in serial.log, before init's exit line.
    script = "yes chatty-output-line | head -n 40000; echo TAIL-$((6*7)); exit 4"
    command = ["/bin/sh", "-c", script, "x" * 6000]
    vm = harness.define("oci-attach-chatty", "exit 0\n", rootfs=rootfs, web_terminal={},
                        boot_args=BOOT, kind="job", workload={"command": command, "tty": True})
    harness.action(vm, "start")
    harness.state(vm, "stopped")
    assert harness.output(vm, "exit-code") == b"4\n", harness.console(vm)[-2000:]
    console = harness.console(vm)
    # Only the helper's copy truncates, so this also shows the long argv registered.
    notice = console.rfind("[firemage] serial output truncated")
    assert 0 <= notice < console.index("TAIL-42") < console.index("exited with status 4"), \
        console[-2000:]
    print("PASS CLI attach: a chatty TTY Job with a 6 KB argv keeps its tail in serial.log", flush=True)


def verify_mounted(harness, rootfs):
    source = harness.mount_root / "attach"
    source.mkdir(mode=0o755)
    os.chown(source, harness.uid_base, harness.uid_base)
    mount = harness.request("POST", "/v1/mounts", {
        "name": "attach-freezer", "source": {"kind": "local", "path": str(source)},
        "conflict_policy": "host-wins",
        "limits": {"max_entries": 1000, "max_file_bytes": 1048576,
                   "max_total_bytes": 8388608},
    })
    # A command override is sourced twice on the mount path; the wrap must apply once.
    vm = harness.define("oci-attach-mounts", "exit 0", rootfs=rootfs, web_terminal={},
                        boot_args=BOOT, kind="persistent",
                        workload={"command": ["/bin/sh", "-i"], "tty": True},
                        mounts=[{"mount_id": mount["id"], "guest_path": "/workspace"}])
    try:
        harness.action(vm, "start")
        shell = ready(harness, vm)
        output = run(shell, "cat /proc/$$/cgroup; echo CGROUP-$((1+1))", "CGROUP-2")
        assert re.search(r"0::/firemage-workload\s", output), output[-800:]
        # One `--main` process: the runner and the mount script only carry it as arguments.
        count = ("n=0; for f in /proc/[0-9]*/cmdline; do "
                 f"case \"$({{ tr '\\0' ' ' < $f; }} 2>/dev/null)\" in '{HELPER} --main '*) n=$((n+1));; esac; "
                 "done; echo WRAPS=$n")
        run(shell, count, "WRAPS=1")
        # `exit 3` while attached: the CLI exits 3 and the VM keeps running.
        shell.write("exit 3\r")
        code, output = shell.wait()
        assert code == 3 and "the VM keeps running" in output, (code, output)
        assert harness.request("GET", f"/v1/vms/{vm}")["state"] == "running"
        code, output = Shell(harness, [vm], verb="attach").wait()
        assert code == 3 and "CGROUP-2" in output, (code, output)
        assert sessions(harness, vm)["main"]["state"] == "exited"
    finally:
        with contextlib.suppress(Exception):
            harness.action(vm, "stop")
            harness.request("PUT", f"/v1/vms/{vm}/mounts", {"mounts": []})
        with contextlib.suppress(Exception):
            harness.request("DELETE", f"/v1/mounts/{mount['id']}")
    print("PASS CLI attach with mounts: main runs in the freezer group, exits 3 while attached, "
          "and its tombstone replays", flush=True)
