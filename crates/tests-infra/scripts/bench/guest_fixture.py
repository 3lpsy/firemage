"""Local-only daemon and guest lifecycle for the embedded mount benchmark suite."""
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

from contract import clean_environment, cleanup_phase, stop_group


def wait_for(predicate, timeout=120):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = predicate()
        if value:
            return value
        time.sleep(0.1)
    raise TimeoutError("guest benchmark condition did not become true")


class GuestFixture:
    def __init__(self, binary, helper, fixtures, results):
        self.binary, self.helper, self.fixtures = Path(binary), Path(helper), Path(fixtures)
        self.results = Path(results)
        self.directory = Path(tempfile.mkdtemp(prefix="fm-mount-bench-", dir="/var/lib"))
        self.directory.chmod(0o755)
        self.data = self.directory / "data"
        self.mount_root = self.directory / "sources"
        self.mount_root.mkdir(mode=0o755)
        self.cgroup_parent = f"firemage-bench-{os.getpid()}"
        self.vms, self.mounts, self.api_samples = [], [], []
        self.server, self.log, self.token = None, None, None
        from vm.security import unused_identity_range
        self.uid_base, self.uid_count = unused_identity_range()
        self.env = dict(clean_environment(), XDG_CONFIG_HOME=str(self.directory / "config"),
            FIREMAGE_MOUNT_POLICY=f'roots = [{{path = "{self.mount_root}", uid = {self.uid_base}, gid = {self.uid_base}}}]\n'
                f'worker_uid = {self.uid_base}\nworker_gid = {self.uid_base}\n')

    def __enter__(self):
        try:
            self.prepare_disk()
            subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
                "-subj", "/CN=localhost", "-addext", "subjectAltName=IP:127.0.0.1",
                "-addext", "basicConstraints=critical,CA:FALSE", "-addext", "keyUsage=critical,digitalSignature,keyEncipherment",
                "-addext", "extendedKeyUsage=serverAuth", "-keyout", str(self.directory / "key.pem"),
                "-out", str(self.directory / "cert.pem")], env=self.env, check=True, capture_output=True, timeout=30)
            scripts = Path(__file__).resolve().parent.parent
            spec = importlib.util.spec_from_file_location("bench_bootstrap", scripts / "test-cli.py")
            module = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(module)
            module.BINARY = self.binary
            module.prompted(["user", "bootstrap", "benchmark", "--data-dir", str(self.data)], self.env, 2)
            context = ssl.create_default_context(cafile=self.directory / "cert.pem")
            self.opener = urllib.request.build_opener(urllib.request.ProxyHandler({}),
                                                       urllib.request.HTTPSHandler(context=context))
            with socket.socket() as reservation:
                reservation.bind(("127.0.0.1", 0))
                port = reservation.getsockname()[1]
            self.base = f"https://127.0.0.1:{port}"
            self.log = (self.results / "mount-bench-daemon.log").open("wb")
            self.server = subprocess.Popen([str(self.binary), "serve", "--listen", f"127.0.0.1:{port}",
                "--data-dir", str(self.data), "--tls-cert", str(self.directory / "cert.pem"),
                "--tls-key", str(self.directory / "key.pem"), *self.runtime_arguments()],
                env=self.env, stdout=self.log, stderr=self.log, start_new_session=True)
            def ready():
                if self.server.poll() is not None:
                    raise RuntimeError("benchmark daemon exited before readiness")
                try:
                    return self.request("GET", "/health")["status"] == "ok"
                except urllib.error.URLError:
                    return False
            wait_for(ready, 30)
            self.token = self.request("POST", "/v1/auth/login", {
                "username": "benchmark", "password": module.PASSWORD.decode().strip()})["token"]
            return self
        except BaseException:
            self.__exit__(None, None, None)
            raise

    def prepare_disk(self):
        from vm.fixture import ensure_directories, ensure_runtime_permissions, inode_metadata, write_commands
        self.rootfs = self.directory / "rootfs.ext4"
        shutil.copyfile(self.fixtures / "rootfs.ext4", self.rootfs)
        with self.rootfs.open("r+b") as disk:
            disk.truncate(1024 * 1024 * 1024)
        check = subprocess.run(["e2fsck", "-fy", str(self.rootfs)], capture_output=True, timeout=60)
        if check.returncode not in (0, 1):
            raise RuntimeError("private benchmark rootfs check failed")
        subprocess.run(["resize2fs", str(self.rootfs)], check=True, capture_output=True, timeout=60)
        ensure_runtime_permissions(self.rootfs)
        ensure_directories(self.rootfs, {Path("/usr/local/bin"), Path("/run")})
        init = Path(__file__).resolve().parent.parent / "vm/init.sh"
        copies = [(init, "/init"), (self.helper, "/usr/local/bin/firemage-guest")]
        commands = []
        for path, target in copies:
            if any(char in str(path) for char in '\n\r" '):
                raise ValueError("unsafe debugfs source path")
            commands += [f"rm {target}", f"write {path} {target}", f"set_inode_field {target} uid 0",
                         f"set_inode_field {target} gid 0", f"set_inode_field {target} mode 0100755"]
        write_commands(self.rootfs, commands)
        records = inode_metadata(self.rootfs, [Path(target) for _, target in copies])
        for path, target in copies:
            if records[target] is None or records[target]["size"] != path.stat().st_size or records[target]["mode"] != 0o755:
                raise AssertionError("candidate guest helper was not installed in the private rootfs")
        self.kernel_dir = self.directory / "kernels"
        self.kernel_dir.mkdir()
        shutil.copyfile(self.fixtures / "kernel", self.kernel_dir / "kernel")

    def runtime_arguments(self):
        return ["--jailer-uid-base", str(self.uid_base), "--jailer-uid-count", str(self.uid_count),
                "--jailer-cgroup-parent", self.cgroup_parent,
                "--local-asset-roots", f"{self.fixtures.resolve()},{self.directory}",
                "--kernel-dir", str(self.kernel_dir)]

    def request(self, method, path, body=None, timeout=30):
        headers = {"Content-Type": "application/json"}
        if self.token:
            headers["Authorization"] = "Bearer " + self.token
        request = urllib.request.Request(self.base + path, method=method, headers=headers,
            data=None if body is None else json.dumps(body).encode())
        started = time.monotonic_ns()
        with self.opener.open(request, timeout=timeout) as response:
            payload = response.read(4 * 1024 * 1024)
        self.api_samples.append({"method": method, "path": path, "wall_ns": time.monotonic_ns() - started})
        return json.loads(payload) if payload else None

    def mount(self, name):
        path = self.mount_root / name
        path.mkdir(mode=0o755)
        os.chown(path, self.uid_base, self.uid_base)
        item = self.request("POST", "/v1/mounts", {"name": name, "source": {"kind": "local", "path": str(path)},
            "ignore": [], "conflict_policy": "host-wins", "limits": {"max_entries": 100000,
            "max_file_bytes": 256 * 1024 * 1024, "max_total_bytes": 1024 * 1024 * 1024}})
        self.mounts.append(item["id"])
        return item["id"], path

    def own(self, root):
        for directory, dirs, files in os.walk(root):
            for path in [Path(directory), *[Path(directory) / name for name in dirs + files]]:
                os.chown(path, self.uid_base, self.uid_base, follow_symlinks=False)

    def define(self, name, script, mounts):
        item = self.request("POST", "/v1/vms", {"name": name, "kind": "persistent",
            "kernel": {"kind": "kernel", "name": "kernel"}, "rootfs": {"kind": "local", "path": str(self.rootfs)},
            "boot_args": "console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw init=/init",
            "memory_mib": 256, "mount_init": "managed-v1", "mounts": mounts,
            "files": [{"path": "run.sh", "content": script}]})
        self.vms.append(item["id"])
        return item["id"]

    def action(self, vm, action):
        return self.request("POST", f"/v1/vms/{vm}/actions", {"action": action}, timeout=450)

    def console(self, vm):
        path = self.data / "vms" / vm / "serial.log"
        return path.read_text(errors="replace") if path.exists() else ""

    @cleanup_phase()
    def __exit__(self, *_):
        from vm.security import cleanup_cgroup
        errors = []
        if self.server is not None:
            for vm in self.vms:
                log = self.data / "vms" / vm / "serial.log"
                if log.exists():
                    shutil.copyfile(log, self.results / f"mount-bench-{vm}.log")
                try:
                    self.action(vm, "stop")
                    self.request("DELETE", f"/v1/vms/{vm}")
                except Exception as error:
                    errors.append(str(error))
            stop_group(self.server)
        if self.log:
            self.log.close()
        if self.data.exists():
            with (self.results / "mount-bench-cleanup.log").open("wb") as log:
                result = subprocess.run([str(self.binary), "direct", "--data-dir", str(self.data),
                    *self.runtime_arguments(), "dispose", "--yes", "--force"], env=self.env,
                    stdout=log, stderr=log, timeout=450)
            if result.returncode:
                raise RuntimeError(f"owned guest cleanup failed; retained {self.directory}")
        for parent in (self.cgroup_parent, self.cgroup_parent + "-services"):
            cleanup_cgroup(parent)
            if (Path("/sys/fs/cgroup") / parent).exists():
                raise RuntimeError(f"benchmark cgroup remains; retained {self.directory}")
        shutil.rmtree(self.directory)
        if errors:
            raise RuntimeError("guest API cleanup failed before final disposal: " + "; ".join(errors))
