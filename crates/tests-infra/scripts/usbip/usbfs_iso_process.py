"""Confined adapter/validator pair with a disposable cgroup teardown boundary."""
import contextlib
import ctypes
import os
from pathlib import Path
import signal
import socket
import subprocess
import sys
import uuid

from .usbfs_cases import stop_group
from .usbfs_supervisor import ready, owned_worker
from .usbfs_observer import Observer


def exec_child():
    parent, group, binary, *arguments = sys.argv[2:]
    parent = int(parent)
    group = Path(group).resolve(strict=True)
    assert group.parent == Path("/sys/fs/cgroup") and group.name.startswith("fm-usbfs-iso-")
    assert os.getppid() == parent and ctypes.CDLL(None, use_errno=True).prctl(1, signal.SIGKILL) == 0
    assert os.getppid() == parent, "ISO lease owner exited"
    (group / "cgroup.procs").write_text(str(os.getpid()))
    os.execv(binary, [binary, *arguments])


class Pipeline:
    def __init__(self, arguments, results, host, data, label):
        self.arguments, self.results, self.host, self.data, self.label = arguments, results, host, data, label
        self.processes, self.observers, self.pidfds = [], [], []
        self.stack = contextlib.ExitStack()
        self.group = Path("/sys/fs/cgroup") / ("fm-usbfs-iso-" + uuid.uuid4().hex)

    def launch(self, binary, values, descriptors, name):
        log = self.stack.enter_context((self.results / f"usbfs-iso-{self.label}-{name}.log").open("wb"))
        process = subprocess.Popen([sys.executable, "-m", "usbip.usbfs_iso_process", "--exec", str(os.getpid()),
                                   str(self.group), str(binary), *map(str, values)],
                                  pass_fds=descriptors, stdout=subprocess.PIPE, stderr=log,
                                  cwd=Path(__file__).parents[1])
        self.processes.append(process)
        value = ready(process)
        self.pidfds.append(owned_worker(value["pid"], process.pid))
        return process

    def __enter__(self):
        try:
            self.group.mkdir()
            self.host.quiesced = False
            first, second = socket.socketpair()
            with first, second:
                adapter_observer, relay_observer = Observer(self.host), Observer(self.host)
                self.observers.extend([adapter_observer, relay_observer])
                device = self.host.device_fd
                fds = (device, first.fileno(), adapter_observer.child.fileno())
                self.launch(self.arguments.adapter, [*fds, 65534, 65534], fds, "adapter")
                self.host.handed_off()
                first.close()
                adapter_observer.child.close()
                fds = (second.fileno(), self.data.fileno(), relay_observer.child.fileno())
                self.launch(self.arguments.relay, ["--synthetic", *fds, 65534, 65534], fds, "validator")
                second.close()
                relay_observer.child.close()
                self.data.close()
            return self
        except BaseException as error:
            self.__exit__(type(error), error, error.__traceback__)
            raise

    def __exit__(self, kind, primary, traceback):
        errors = []
        # A fresh launcher owns inherited FDs before joining the cgroup; reap it before trusting group emptiness.
        for process in self.processes:
            try:
                if process.poll() is None:
                    process.kill()
                process.wait(timeout=10)
                if process.stdout:
                    process.stdout.close()
            except Exception as error:
                errors.append(str(error))
        try:
            stop_group(self.group)
        except Exception as error:
            errors.append(str(error))
        if not errors:
            self.host.quiesced = True
        for descriptor in self.pidfds:
            os.close(descriptor)
        for observer in self.observers:
            try:
                observer.close()
                assert not observer.errors, observer.errors
            except Exception as error:
                errors.append(str(error))
        self.data.close()
        self.stack.__exit__(kind, primary, traceback)
        if errors:
            if primary:
                primary.add_note(f"ISO process cleanup: {errors}")
            else:
                raise AssertionError(errors)


if __name__ == "__main__":
    assert sys.argv[1] == "--exec"
    exec_child()
