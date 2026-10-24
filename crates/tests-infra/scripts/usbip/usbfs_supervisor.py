"""Disposable root lease owner used to verify parent-death USBFS ordering."""
import ctypes
import faulthandler
import json
import os
from pathlib import Path
import select
import signal
import socket
import subprocess
import sys
from types import SimpleNamespace

from .common import wait_for
from .usbfs_host import Claim
from .usbfs_observer import Observer


def exec_child():
    expected = int(sys.argv[2])
    assert expected > 1 and os.getppid() == expected, "lease owner exited before child startup"
    assert ctypes.CDLL(None, use_errno=True).prctl(1, signal.SIGKILL) == 0
    if os.getppid() != expected:
        os._exit(1)
    os.execv(sys.argv[3], sys.argv[3:])


def command(binary, *arguments):
    # Set parent-death handling in a fresh interpreter, never in a threaded preexec callback.
    return [sys.executable, "-m", "usbip.usbfs_supervisor", "--exec", str(os.getpid()), binary, *arguments]


def ready(process):
    assert select.select([process.stdout], [], [], 15)[0], "confined USBFS process startup timed out"
    row = json.loads(process.stdout.readline(4096))
    assert row["ready"], row
    return row


def owned_worker(pid, parent):
    descriptor = os.pidfd_open(pid)
    try:
        assert int(Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[1]) == parent
        return descriptor
    except BaseException:
        os.close(descriptor)
        raise


def main():
    faulthandler.enable()
    faulthandler.dump_traceback_later(30, repeat=True)
    assert len(sys.argv) == 8, "supervisor arguments"
    busid, serial, data_fd, relay, adapter, results, mode = sys.argv[1:]
    device = Path("/sys/bus/usb/devices") / busid
    gadget = SimpleNamespace(device=device, serial=serial, stop_echo=lambda: None,
                             devid=(int((device / "busnum").read_text()) << 16) | int((device / "devnum").read_text()))
    group = Path(os.environ["FIREMAGE_USBFS_PROOF_CGROUP"])
    assert group.parent == Path("/sys/fs/cgroup") and group.name.startswith("fm-usbfs-proof-")
    (group / "cgroup.procs").write_text(str(os.getpid()))
    claim = Claim(gadget)
    processes, observers, logs, workers = [], [], [], []
    result = {"mode": mode}
    primary = None
    try:
        print("USBFS_STAGE take ownership", file=sys.stderr, flush=True)
        device_fd = claim.takeover()
        print("USBFS_STAGE ownership acquired", file=sys.stderr, flush=True)
        if mode == "partial":
            raise RuntimeError("injected failure after FD-scoped configuration reset")
        adapter_wire, relay_wire = socket.socketpair(socket.AF_UNIX, socket.SOCK_STREAM)
        with adapter_wire, relay_wire, socket.socket(fileno=int(data_fd)) as data:
            adapter_observer, relay_observer = Observer(claim), Observer(claim)
            observers.extend([adapter_observer, relay_observer])
            for name in ("usbfs-adapter.log", "usbip-relay.log"):
                logs.append((Path(results) / name).open("ab"))
            adapter_process = subprocess.Popen(command(adapter, str(device_fd), str(adapter_wire.fileno()),
                str(adapter_observer.child.fileno()), "65534", "65534"),
                pass_fds=(device_fd, adapter_wire.fileno(), adapter_observer.child.fileno()),
                stdout=subprocess.PIPE, stderr=logs[0])
            processes.append(adapter_process)
            claim.handed_off()
            adapter_wire.close()
            adapter_observer.child.close()
            adapter_ready = ready(adapter_process)
            workers.append(owned_worker(adapter_ready["pid"], adapter_process.pid))
            relay_process = subprocess.Popen(command(relay, "--synthetic", str(relay_wire.fileno()), str(data.fileno()),
                str(relay_observer.child.fileno()), "65534", "65534"),
                pass_fds=(relay_wire.fileno(), data.fileno(), relay_observer.child.fileno()),
                stdout=subprocess.PIPE, stderr=logs[1])
            processes.append(relay_process)
            relay_wire.close()
            relay_observer.child.close()
            data.close()
            relay_ready = ready(relay_process)
            workers.append(owned_worker(relay_ready["pid"], relay_process.pid))
            print(json.dumps({"ready": True, "owner": os.getpid(), "adapter": adapter_process.pid,
                              "relay": relay_process.pid, "adapter_worker": adapter_ready.get("pid"),
                              "relay_worker": relay_ready["pid"]}), flush=True)
        instruction = sys.stdin.readline(64).strip()
        assert instruction == "finish", "invalid lease supervisor command"
        for process in processes:
            process.wait(timeout=15)
        result["layout_confirmations"] = [observer.confirmations for observer in observers]
    except BaseException as error:
        primary = error
        result["error"] = str(error)
        if mode != "partial":
            raise
        assert "injected failure" in str(error), error
    finally:
        errors = []
        for process in reversed(processes):
            try:
                if process.poll() is None:
                    process.kill()
                process.wait(timeout=10)
                if process.stdout:
                    process.stdout.close()
            except Exception as error:
                errors.append(str(error))
        for worker in workers:
            try:
                assert select.select([worker], [], [], 15)[0], "confined USBFS worker did not exit"
            except Exception as error:
                errors.append(str(error))
            finally:
                os.close(worker)
        for observer in observers:
            try:
                observer.close()
            except Exception as error:
                errors.append(str(error))
        try:
            if len(workers) == len(processes) and not errors:
                wait_for("all confined descendants exited",
                         lambda: (group / "cgroup.procs").read_text().split() == [str(os.getpid())], 15)
                print("USBFS_STAGE restore original", file=sys.stderr, flush=True)
                result["restored_original"] = claim.restore()
                print("USBFS_STAGE original restored", file=sys.stderr, flush=True)
            else:
                result["restored_original"] = False
                result["deferred_to_outer_recovery"] = True
        except Exception as error:
            errors.append(str(error))
        for log in logs:
            log.close()
        result["observer_errors"] = [observer.errors for observer in observers]
        result["cleanup_errors"] = errors
        (Path(results) / ("usbfs-" + mode + ".json")).write_text(json.dumps(result, indent=2) + "\n")
        if errors:
            if primary is None:
                raise AssertionError(errors)
            primary.add_note(str(errors))
        if mode == "partial":
            assert not errors, errors


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "--exec":
        exec_child()
    else:
        main()
