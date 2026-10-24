"""Own one mounted FunctionFS vendor fixture and its bounded userspace responder."""
import json
import os
from pathlib import Path
import select
import subprocess
import sys


class FunctionFs:
    def __init__(self, device):
        self.path = device.directory / "functionfs"
        self.name = device.function.name.removeprefix("ffs.")
        self.process = None
        self.mounted = False

    def start(self):
        self.path.mkdir()
        try:
            subprocess.run(["mount", "-t", "functionfs", self.name, str(self.path)],
                           check=True, timeout=10)
            self.mounted = True
            self.process = subprocess.Popen([sys.executable, "-m", "usbip.functionfs_worker",
                str(self.path), str(os.getpid())], cwd=Path(__file__).parents[1],
                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, text=True)
            assert select.select([self.process.stdout], [], [], 15)[0], "FunctionFS startup timed out"
            ready = json.loads(self.process.stdout.readline(1024))
            assert ready == {"ready": True, "pid": self.process.pid}, ready
        except BaseException as error:
            try:
                self.close()
            except Exception as cleanup:
                error.add_note(f"FunctionFS setup cleanup: {cleanup}")
            raise

    def stop(self):
        # Pending endpoint reads must end before configfs can unbind the gadget.
        errors = []
        if self.process:
            process = self.process
            status = process.poll()
            try:
                if status is None:
                    process.kill()
            except Exception as error:
                errors.append(str(error))
            try:
                process.wait(timeout=10)
                process.stdout.close()
                self.process = None
            except Exception as error:
                errors.append(str(error))
            if status is not None:
                errors.append(f"FunctionFS responder exited unexpectedly: {status}")
        assert not errors, errors

    def close(self):
        errors = []
        try:
            self.stop()
        except Exception as error:
            errors.append(str(error))
        if self.mounted and self.process is None:
            try:
                subprocess.run(["umount", str(self.path)], check=True, timeout=10)
                self.mounted = False
            except Exception as error:
                errors.append(str(error))
        if not self.mounted and self.path.exists():
            try:
                self.path.rmdir()
            except Exception as error:
                errors.append(str(error))
        assert not errors, errors
