"""Guest-side privilege probes; the root workload deliberately survives helper failure."""
import errno
import os
from pathlib import Path
import signal
import socket
import time


def probe_ports():
    child = os.fork()
    if child == 0:
        try:
            os.setgroups([])
            os.setgid(65534)
            os.setuid(65534)
            for port in (1020, 1021, 1022, 1023):
                with socket.socket(socket.AF_VSOCK, socket.SOCK_STREAM) as listener:
                    try:
                        listener.bind((socket.VMADDR_CID_ANY, port))
                    except OSError as error:
                        assert error.errno in (errno.EACCES, errno.EPERM), (port, error)
                    else:
                        raise AssertionError(f"unprivileged process bound reserved port {port}")
            os._exit(0)
        except BaseException as error:
            print(f"FIREMAGE_CONTROL_PROBE_FAILED: {error}", flush=True)
            os._exit(1)
    assert os.waitpid(child, 0)[1] == 0, "non-root vsock bind probe failed"


ready = Path("/run/firemage-control/ready")
boot = Path("/proc/sys/kernel/random/boot_id").read_text()
deadline = time.monotonic() + 15
while not ready.exists() or ready.read_text() != boot:
    assert time.monotonic() < deadline, "control service did not become ready"
    time.sleep(0.1)
count = 0
failed = False
while True:
    if not failed and Path("/tmp/fail-control").exists():
        helpers = []
        for process in Path("/proc").glob("[0-9]*/cmdline"):
            try:
                arguments = process.read_bytes().split(b"\0")
            except (FileNotFoundError, ProcessLookupError):
                continue
            if b"--control" in arguments:
                helpers.append(int(process.parent.name))
        assert len(helpers) == 1, helpers
        os.kill(helpers[0], signal.SIGKILL)
        deadline = time.monotonic() + 5
        while True:
            try:
                state = Path(f"/proc/{helpers[0]}/stat").read_text().rsplit(") ", 1)[1]
            except FileNotFoundError:
                break
            if state.startswith("Z "):
                break
            assert time.monotonic() < deadline, "control service did not exit"
            time.sleep(0.05)
        failed = True
        print("FIREMAGE_CONTROL_FAILED", flush=True)
    probe_ports()
    count += 1
    print(f"FIREMAGE_CONTROL_PORTS_SECURE {count}", flush=True)
    time.sleep(0.25)
