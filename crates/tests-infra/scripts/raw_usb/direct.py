"""Daemonless raw USB jobs with persisted grants and actual unprivileged guest I/O."""
import contextlib
import json
from pathlib import Path
import sqlite3
import subprocess
import tomllib

from usbip.usbfs_fd import interfaces
from vm.harness import wait_for
from vm.database import wait_snapshot
from vm.logs import preserve as preserve_logs
from vm.security import cleanup_cgroup
from vm.service_maps_model import toml
from .disk import files
from .fixture import Fixture, Guest
from .cases import journal


def verify(harness):
    with Fixture(harness, report_name="raw-usb-direct.json") as fixture:
        gadget = fixture.gadget()
        with DirectGuest(fixture) as guest:
            vendor = int((gadget.device / "idVendor").read_text(), 16)
            product = int((gadget.device / "idProduct").read_text(), 16)
            selector = f"usb:{vendor:04x}:{product:04x}:{gadget.serial}"
            device = guest.value("hardware", "enroll", selector, "--alias", "direct-usb")
            assert device["identity"]["kind"] == "raw-usb" and device["lifetime"] == "durable", device
            guest.value("hardware", "grant", device["id"], "--vm", guest.vm, "--access", "raw-usb")
            guest.run("hardware", "recording", "--vm", guest.vm, "true")
            status = guest.status()
            assert all(port is None for port in status["endpoints"].values()), status
            assert not guest.run("vm", "hardware", "env", guest.vm).stdout.strip(), "raw USB invented client settings"
            harness.stop_server()
            boots, runs, leases = [], [], []
            for attempt in range(2):
                gadget.stop_echo()
                guest.start(attempt)
                current = guest.call({"op": "status"})
                assert current["network"] == ["lo"] and current["mdev"], current
                boots.append(current["boot"])
                guest.open(gadget, f"direct-{attempt}")
                assert guest.call({"op": "access", "serial": gadget.serial, "uid": 2001})["denied"] == 2
                assert guest.call({"op": "protected", "uid": 2000})["protected"]
                lease = wait_snapshot("direct attached journal", lambda deadline: guest.journal(deadline=deadline),
                                      guest.attached_journal, 90)
                leases.append(lease[0][:2])
                workers = Path("/sys/fs/cgroup") / (guest.group + "-usb") / ("usb-" + lease[0][0])
                assert "populated 1" in (workers / "cgroup.events").read_text().splitlines()
                denied = guest.run("hardware", "revoke", device["id"], "--vm", guest.vm, check=False)
                assert denied.returncode != 0 and "using this data directory" in denied.stderr, denied.stderr
                guest.exchange(f"direct-{attempt}")
                guest.call({"op": "stream-close", "name": f"direct-{attempt}"})
                assert guest.call({"op": "finish"})["finished"]
                guest.finish()
                assert not guest.journal(), "completed direct job retained a physical lease"
                assert not workers.exists(), "completed direct job retained its USB worker group"
                assert (gadget.device / "driver").resolve(strict=True) == gadget.original_driver
                assert (gadget.device / "bConfigurationValue").read_text().strip() == gadget.host_configuration
                assert interfaces(gadget.device) == gadget.host_interfaces
                assert gadget.host_exchange() == 2816
                output = harness.directory / f"direct-raw-result-{attempt}"
                guest.run("vm", "file", "cp", guest.vm, "firemage/output/result", output)
                assert output.read_text() == "raw-usb-direct-ok\n"
                run = guest.value("vm", "run", "list", guest.vm)["runs"][0]["id"]
                runs.append(run)
                events = guest.value("hardware", "events", "--vm", guest.vm, "--run", run, "--limit", "500")["events"]
                assert events and all(event["run_id"] == run for event in events), events
                assert any(event["operation"] == "transfer" and event.get("raw_usb", {}).get("completed", 0) > 0
                           for event in events), events
                fixture.report[f"run_{attempt}"] = {"run_id": run, "lease": leases[-1], "events": events}
                assert guest.status()["desired"] == status["desired"], "direct job changed its durable grant"
            assert len(set(boots)) == len(set(runs)) == len(set(leases)) == 2, (boots, runs, leases)
            guest.run("hardware", "revoke", device["id"], "--vm", guest.vm)
            guest.run("vm", "delete", guest.vm)
            guest.vm = None
            fixture.report.update(daemonless=True, persisted_backend=True, exact_selector=True,
                                  no_network=True, nonroot_raw_and_class=True, nonroot_denied=True,
                                  direct_lock=True, fresh_job_authority=True, host_restored=True)
    print("PASS direct raw USB: persisted exact grants, no NIC, non-root device I/O, fresh jobs and host restoration", flush=True)


class DirectGuest(Guest):
    def __init__(self, fixture):
        self.fixture, self.harness = fixture, fixture.harness
        self.data = self.harness.directory / "direct-raw-usb"
        self.group = self.harness.cgroup_parent + "-raw-direct"
        self.environment = dict(self.harness.env)
        self.prefix = [str(self.harness.binary), "direct", "-d", str(self.data)]
        self.vm = self.process = self.output = None
        self.pid = self.vsock = self.boot = None

    def run(self, *arguments, check=True):
        result = subprocess.run(self.prefix + list(map(str, arguments)), env=self.environment,
                                capture_output=True, text=True, timeout=180)
        if check:
            assert result.returncode == 0, f"direct raw USB {arguments}: {result.stderr[-4096:]}"
        return result

    def value(self, *arguments):
        return json.loads(self.run(*arguments).stdout)

    def __enter__(self):
        try:
            self.run("--jailer-uid-base", self.harness.uid_base, "--jailer-uid-count", self.harness.uid_count,
                     "--jailer-cgroup-parent", self.group, "--local-asset-roots", self.harness.directory, "init")
            self.environment.pop("FIREMAGE_HARDWARE")
            hardware = tomllib.loads((self.data / "firemage.toml").read_text())["server"]["hardware"]
            assert hardware["raw_usb"]["enabled"] and hardware["uid"] == self.harness.uid_base, hardware
            self.run("kernel", "upload", self.harness.kernel_dir / "hardware", "--alias", "direct-hardware")
            spec = {"name": "direct-raw-usb", "kind": "job", "memory_mib": 512,
                    "security": {"mode": "jailed"}, "mount_init": "managed-v1",
                    "rootfs": {"kind": "local", "path": str(self.fixture.disk)}, "files": files(),
                    "boot_args": "console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw init=/init"}
            document = self.harness.directory / "direct-raw-usb.toml"
            document.write_text('version=1\nkernel_alias="direct-hardware"\n[vm]\n' + toml(spec))
            self.vm = self.value("vm", "import", "--file", document)["id"]
            return self
        except BaseException as error:
            self.__exit__(type(error), error, error.__traceback__)
            raise

    def status(self):
        return self.value("hardware", "status", "--vm", self.vm)

    def journal(self, *, deadline=None):
        return journal(self, self.vm, deadline=deadline)

    def attached_journal(self, rows):
        assert len(rows) <= 1, rows
        return rows if rows and rows[0][2] == "attached" else None

    def start(self, attempt):
        self.log = self.harness.results / f"direct-raw-usb-{attempt}.log"
        self.output = self.log.open("w")
        self.process = subprocess.Popen(self.prefix + ["vm", "start", self.vm], env=self.environment,
                                        stdout=self.output, stderr=self.output)
        def ready():
            assert self.process.poll() is None, self.log.read_text(errors="replace")[-4096:]
            try:
                self.refresh_transport()
                return self.call({"op": "status"})
            except (OSError, EOFError, AssertionError):
                return None
        self.boot = wait_for("direct raw USB guest", ready)["boot"]

    def finish(self):
        assert self.process.wait(timeout=60) == 0, self.log.read_text(errors="replace")[-4096:]
        self.output.close()
        self.output = self.process = None

    def record_failure(self, primary):
        evidence = {"error": str(primary)[:4096]}
        try:
            with contextlib.closing(sqlite3.connect((self.data / "firemage.db").as_uri() + "?mode=ro",
                                                    uri=True, timeout=1)) as db:
                row = db.execute("SELECT revision,pending,error FROM vm_hardware WHERE vm_id=?", (self.vm,)).fetchone()
                evidence["hardware"] = dict(zip(("revision", "pending", "error"), row)) if row else None
                evidence["leases"] = db.execute("SELECT id,generation,stage FROM hardware_usb_leases WHERE vm_id=?",
                                                 (self.vm,)).fetchall()
        except Exception as error:
            evidence["diagnostic_error"] = str(error)[:1024]
        self.fixture.report["direct_failure"] = evidence

    def __exit__(self, _kind, primary, _traceback):
        if primary is not None:
            self.record_failure(primary)
        errors = []
        try:
            if self.process and self.process.poll() is None:
                self.process.terminate()
                try:
                    self.process.wait(timeout=20)
                except subprocess.TimeoutExpired:
                    self.process.kill()
                    self.process.wait(timeout=10)
        except Exception as error:
            errors.append(f"foreground job cleanup: {error}")
        try:
            if self.output:
                self.output.close()
        except Exception as error:
            errors.append(f"foreground log cleanup: {error}")
        if self.data.exists():
            try:
                preserve_logs(self.data, self.harness.results, direct=True)
            except Exception as error:
                errors.append(f"guest logs: {error}")
            try:
                self.run("dispose", "--yes")
                assert not self.data.exists(), "direct raw disposal retained state"
            except Exception as error:
                errors.append(str(error))
        for group in (self.group, self.group + "-usb"):
            try:
                cleanup_cgroup(group)
            except Exception as error:
                errors.append(f"cgroup cleanup {group}: {error}")
        self.fixture.report["direct_cleanup_errors"] = errors
        if errors:
            if primary is not None:
                primary.add_note(f"direct raw USB cleanup failed: {errors}")
            else:
                raise AssertionError(f"direct raw USB cleanup failed: {errors}")
