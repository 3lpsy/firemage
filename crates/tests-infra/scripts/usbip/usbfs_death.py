"""Kill the lease owner only after observing its adapter inside a real reset ioctl."""
from pathlib import Path
import threading
import time

from .common import request


def reset_syscall(group):
    for pid in (group / "cgroup.procs").read_text().split():
        process = Path("/proc") / pid
        try:
            arguments = (process / "cmdline").read_bytes().split(b"\0")
            if b"--internal-usbfs-adapter" not in arguments:
                continue
            for task in (process / "task").iterdir():
                fields = (task / "syscall").read_text().split()
                if len(fields) >= 3 and fields[0] == "16" and int(fields[2], 16) == 0x5514:
                    return {"pid": int(pid), "thread": int(task.name), "ioctl": "USBDEVFS_RESET"}
        except (FileNotFoundError, ProcessLookupError):
            continue
    return None


def during_reset(group, owner, guest):
    outcome = {}

    def mutate():
        try:
            outcome["reply"] = request(guest.vsock, {"op": "usbfs-reset"})
        except Exception as error:
            outcome["error"] = str(error)

    thread = threading.Thread(target=mutate, daemon=True)
    thread.start()
    observed = None
    try:
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline and thread.is_alive():
            observed = reset_syscall(group)
            if observed:
                owner.kill()
                owner.wait(timeout=10)
                break
            time.sleep(0.001)
        assert observed, f"did not observe an active USBFS reset syscall: {outcome}"
    finally:
        if owner.poll() is None:
            owner.kill()
        owner.wait(timeout=10)
        thread.join(timeout=20)
    assert not thread.is_alive(), "guest reset did not finish after owner death"
    assert "error" in outcome and "reply" not in outcome, outcome
    return {"observed_in_kernel": observed, "guest_outcome": outcome}
