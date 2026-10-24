"""HTTPS daemon and VM lifecycle helpers for privileged CI acceptance tests."""
import base64
import contextlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import socket
import ssl
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

from progress import stage

from .fixture import prepare
from .cleanup import dispose
from .garage import Garage
from .logs import preserve as preserve_logs
from .security import unused_identity_range
from .service_maps_fixture import policy as service_policy

ROOT = Path(__file__).resolve().parents[4]


def wait_for(description, predicate, timeout=90):
    deadline = time.monotonic() + timeout
    with stage("Waiting for " + description, timeout=timeout) as heartbeat:
        while time.monotonic() < deadline:
            value = predicate()
            if value:
                return value
            heartbeat()
            time.sleep(0.2)
        raise AssertionError(f"Timed out waiting for {description}")


def workload_ready(harness, vm, marker):
    """Capture complete ready lines before Start; these small fixture logs span boots."""
    def count():
        return sum(line.removesuffix("\r") == marker for line in harness.console(vm).split("\n")[:-1])
    before = count()
    return lambda: count() > before


class Harness:
    def __init__(self, *, listen="127.0.0.1"):
        self.binary = Path(os.environ.get("FIREMAGE_TEST_BINARY", ROOT / "dist/firemage")).resolve()
        self.guest_helper = Path(os.environ.get("FIREMAGE_GUEST_BIN_PATH", self.binary.with_name("firemage-guest"))).resolve()
        self.results = Path(os.environ.get("FIREMAGE_CI_RESULTS_DIR", ROOT / "ci-results")).resolve()
        self.fixtures = Path(os.environ.get("FIREMAGE_TEST_FIXTURES", "/opt/firemage/fixtures"))
        self.directory = Path(tempfile.mkdtemp(prefix="fm-vm-", dir="/var/lib"))
        self.data = self.directory / "data"
        self.uid_base, self.uid_count = unused_identity_range()
        self.cgroup_parent = f"firemage-ci-{os.getpid()}"
        self.route_table, self.rule_priority = 61822, 100
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("FIREMAGE_")}
        self.env["XDG_CONFIG_HOME"] = str(self.directory / "config")
        self.env["RUST_LOG"] = ",".join(filter(None, [self.env.get("RUST_LOG", ""),
            "firemage_runtime::svcmap=debug,firemage_svcmap_worker=debug,"
            "firemage_svcmap_proxy::relay=debug,firemage::worker=debug"]))
        # A small full-payload pcap ring lets the VM suite fill and verify the cap quickly.
        self.env["FIREMAGE_NETWORK_PCAP_MAX_BYTES"] = "2097152"
        self.env["FIREMAGE_NETWORK_PCAP_FULL"] = "true"
        # The private OCI registry fixture listens on loopback.
        self.env["FIREMAGE_OUTBOUND_PRIVATE_HOSTS"] = "127.0.0.1"
        self.server = None
        self.token = None
        self.vms = []
        self.networks = []
        self.log = None
        self.garage = None
        self.listen = listen
        with socket.socket(socket.AF_INET6 if ":" in listen else socket.AF_INET) as reservation:
            reservation.bind((listen, 0))
            self.port = reservation.getsockname()[1]

    @property
    def authority(self):
        host = "::1" if self.listen == "::" else self.listen
        return f"[{host}]:{self.port}" if ":" in host else f"{host}:{self.port}"

    @property
    def base(self):
        return f"https://{self.authority}"

    def __enter__(self):
        try:
            assert os.geteuid() == 0, "VM acceptance tests require root on an ephemeral CI VM"
            assert self.binary.is_file() and os.access(self.binary, os.X_OK), self.binary
            for fixture in ("kernel", "rootfs.ext4"):
                assert (self.fixtures / fixture).is_file(), f"Missing VM fixture {fixture}"
            self.mount_root = self.directory / "mount-sources"
            self.mount_root.mkdir(mode=0o755)
            self.garage = Garage(self.directory / "garage", self.results, self.fixtures / "garage")
            self.env["FIREMAGE_MOUNT_POLICY"] = (
                f'roots = [{{path = "{self.mount_root}", uid = {self.uid_base}, gid = {self.uid_base}}}]\n'
                + self.garage.policy() +
                f'allow_remote = true\nworker_uid = {self.uid_base}\nworker_gid = {self.uid_base}\n')
            self.env["FIREMAGE_SERVICE_MAP_POLICY"] = service_policy(self)
            self.env["FIREMAGE_CREDENTIAL_WORKERS"] = (
                f'uid = {self.uid_base}\ngid = {self.uid_base}\nmax_workers_per_vm = 8\n')
            self.kernel_dir = self.directory / "kernels"
            self.kernel_dir.mkdir(mode=0o700)
            shutil.copyfile(self.fixtures / "kernel", self.kernel_dir / "kernel")
            self.rootfs = self.directory / "rootfs.ext4"
            prepare(self.fixtures / "rootfs.ext4", self.rootfs, self.guest_helper)
            self.results.mkdir(parents=True, exist_ok=True)
            cert, key = self.directory / "cert.pem", self.directory / "key.pem"
            subprocess.run([
                "openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
                "-subj", "/CN=localhost", "-addext", "subjectAltName=IP:127.0.0.1,IP:::1",
                "-addext", "basicConstraints=critical,CA:FALSE", "-addext",
                "keyUsage=critical,digitalSignature,keyEncipherment", "-addext",
                "extendedKeyUsage=serverAuth", "-keyout", str(key), "-out", str(cert),
            ], check=True, capture_output=True, timeout=30)
            self.context = ssl.create_default_context(cafile=cert)
            self.opener = urllib.request.build_opener(
                urllib.request.ProxyHandler({}), urllib.request.HTTPSHandler(context=self.context))
            spec = importlib.util.spec_from_file_location("cli_acceptance", ROOT / "crates/tests-infra/scripts/test-cli.py")
            cli = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(cli)
            cli.BINARY = self.binary
            cli.prompted(["user", "bootstrap", "operator", "--data-dir", str(self.data)], self.env, 2)
            self.log = (self.results / "vm-server.log").open("wb")
            os.fchmod(self.log.fileno(), 0o644)
            self.start_server()
            self.token = self.request("POST", "/v1/auth/login", {
                "username": "operator", "password": cli.PASSWORD.decode().strip(),
            })["token"]
            return self
        except BaseException:
            self.__exit__(None, None, None)
            raise

    def start_server(self):
        listen = f"[{self.listen}]:{self.port}" if ":" in self.listen else f"{self.listen}:{self.port}"
        self.server = subprocess.Popen([
            self.binary, "serve", "--listen", listen, "--data-dir", self.data,
            "--tls-cert", self.directory / "cert.pem", "--tls-key", self.directory / "key.pem",
            *self.runtime_arguments(),
        ], env=self.env, stdout=self.log, stderr=self.log)

        def ready():
            assert self.server.poll() is None, "Firemage daemon exited; inspect vm-server.log"
            try:
                return self.request("GET", "/health")["status"] == "ok"
            except urllib.error.URLError:
                return False
        wait_for("HTTPS readiness", ready, 30)

    def runtime_arguments(self):
        return [
            "--jailer-uid-base", str(self.uid_base), "--jailer-uid-count", str(self.uid_count),
            "--jailer-cgroup-parent", self.cgroup_parent,
            "--local-asset-roots", f"{self.fixtures.resolve()},{self.directory}",
            "--kernel-dir", str(self.kernel_dir),
            "--network-route-table", str(self.route_table),
            "--network-rule-priority", str(self.rule_priority),
        ]

    def stop_server(self):
        if self.server is not None:
            self.server.terminate()
            try:
                self.server.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.server.kill()
                self.server.wait(timeout=10)
            self.server = None

    def request(self, method, path, body=None, timeout=30, *, revision=None):
        """JSON API call; `timeout` bounds each socket read, so slow builds pass a larger one."""
        headers = {"Content-Type": "application/json"}
        if revision is not None:
            headers["If-Match"] = revision
        if self.token:
            headers["Authorization"] = f"Bearer {self.token}"
        request = urllib.request.Request(self.base + path, method=method, headers=headers,
                                         data=None if body is None else json.dumps(body).encode())
        try:
            with self.opener.open(request, timeout=timeout) as response:
                data = response.read()
                return json.loads(data) if data else None
        except urllib.error.HTTPError as error:
            raise AssertionError(f"{method} {path}: HTTP {error.code}: {error.read().decode()}") from error

    def define(self, name, script, **extra):
        spec = {
            "name": name, "kernel": {"kind": "kernel", "name": "kernel"},
            "rootfs": {"kind": "local", "path": str(self.rootfs)},
            "boot_args": "console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw init=/init",
            "memory_mib": 128, "files": [{"path": "run.sh", "content": script}],
        }
        spec.update(extra)
        vm = self.request("POST", "/v1/vms", spec)
        self.vms.append(vm["id"])
        return vm["id"]

    def action(self, vm, action, *, timeout=90):
        """Allow bounded lifecycle cleanup; slow initial-sync fixtures provide their own deadline."""
        return self.request("POST", f"/v1/vms/{vm}/actions", {"action": action}, timeout=timeout)

    def state(self, vm, state, timeout=90):
        def reached():
            current = self.request("GET", f"/v1/vms/{vm}")
            assert current["state"] != "failed", current
            return current if current["state"] == state else None
        return wait_for(f"{vm} state {state}", reached, timeout)

    def output(self, vm, name, run=None):
        query = f"&run={run}" if run else ""
        value = self.request("GET", f"/v1/vms/{vm}/files?path=firemage/output/{name}{query}")
        return base64.b64decode(value["base64"], validate=True)

    def runs(self, vm):
        return self.request("GET", f"/v1/vms/{vm}/runs")["runs"]

    def console(self, vm, run=None):
        # Jobs log per run; the latest run is read unless one is named.
        directory = self.data / "vms" / vm
        if run is None:
            runs = self.runs(vm) if self.request("GET", f"/v1/vms/{vm}")["spec"].get("kind") == "job" else []
            run = runs[0]["id"] if runs else None
        path = (directory / "runs" / run if run else directory) / "serial.log"
        return path.read_text(errors="replace") if path.exists() else ""

    def __exit__(self, *_):
        # Preserve evidence before API deletion removes each guest directory.
        preserve_logs(self.data, self.results)
        if self.server is not None:
            for vm in self.vms:
                with contextlib.suppress(Exception):
                    self.action(vm, "stop")
                    self.request("DELETE", f"/v1/vms/{vm}")
            for network in self.networks:
                with contextlib.suppress(Exception):
                    self.request("DELETE", f"/v1/networks/{network}")
        self.stop_server()
        if self.garage:
            self.garage.close()
        if self.log:
            self.log.close()
        dispose(self)
