"""Boot a native OCI import from a private TLS registry on the disposable host."""
import base64
import gzip
import hashlib
import http.server
import json
import platform
import secrets
import shutil
import ssl
import subprocess
import tarfile
import threading

from .harness import wait_for
from .web_shell import verify as verify_web_shell


def digest(path):
    with path.open("rb") as stream:
        return "sha256:" + hashlib.file_digest(stream, "sha256").hexdigest()


def descriptor(path, media_type):
    return {"mediaType": media_type, "size": path.stat().st_size, "digest": digest(path)}


def image_fixture(harness, directory):
    root = directory / "rootfs"
    root.mkdir()
    # The source is the trusted warm fixture, not a guest-written disk.
    subprocess.run(["debugfs", "-R", f"rdump / {root}", str(harness.fixtures / "rootfs.ext4")],
                   check=True, capture_output=True, timeout=60)
    assert (root / "bin/busybox").is_file(), "OCI fixture extraction lacks BusyBox"
    archive = directory / "layer.tar"

    def regular_entries(entry):
        return entry if entry.isfile() or entry.isdir() or entry.issym() or entry.islnk() else None

    with tarfile.open(archive, "w", format=tarfile.PAX_FORMAT) as layer:
        for entry in sorted(root.iterdir()):
            layer.add(entry, arcname=entry.name, filter=regular_entries)
    compressed = directory / "layer.tar.gz"
    with archive.open("rb") as source, gzip.open(compressed, "wb") as target:
        shutil.copyfileobj(source, target)
    config = directory / "config.json"
    config.write_text(json.dumps({
        "architecture": {"x86_64": "amd64", "aarch64": "arm64"}[platform.machine()],
        "os": "linux", "rootfs": {"type": "layers", "diff_ids": [digest(archive)]},
        "config": {"User": "root", "Env": ["IMAGE_VALUE=from-oci"], "WorkingDir": "/",
                   "Entrypoint": ["/bin/sh"], "Cmd": ["/firemage/input/run.sh"]},
    }, separators=(",", ":")))
    manifest = directory / "manifest.json"
    manifest.write_text(json.dumps({
        "schemaVersion": 2, "mediaType": "application/vnd.oci.image.manifest.v1+json",
        "config": descriptor(config, "application/vnd.oci.image.config.v1+json"),
        "layers": [descriptor(compressed, "application/vnd.oci.image.layer.v1.tar+gzip")],
    }, separators=(",", ":")))
    return manifest, config, compressed


def commandless_fixture(directory, original_manifest, original_config):
    config = directory / "commandless-config.json"
    content = json.loads(original_config.read_text())
    del content["config"]["Entrypoint"]
    del content["config"]["Cmd"]
    config.write_text(json.dumps(content, separators=(",", ":")))
    manifest = directory / "commandless-manifest.json"
    content = json.loads(original_manifest.read_text())
    content["config"] = descriptor(config, "application/vnd.oci.image.config.v1+json")
    manifest.write_text(json.dumps(content, separators=(",", ":")))
    return manifest, config


class Registry(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.headers.get("Authorization") != self.server.expected_auth:
            self.server.challenges += 1
            self.send_response(401)
            self.send_header("WWW-Authenticate", 'Basic realm="native-oci-test"')
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        item = self.server.files.get(self.path)
        if item is None:
            self.send_error(404)
            return
        path, content_type = item
        self.server.authorized.add(self.path)
        self.send_response(200)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(path.stat().st_size))
        self.send_header("Docker-Content-Digest", digest(path))
        self.end_headers()
        with path.open("rb") as source:
            shutil.copyfileobj(source, self.wfile)

    def log_message(self, *_):
        pass


def private_oci(harness):
    directory = harness.directory / "private-registry"
    directory.mkdir()
    manifest, config, layer = image_fixture(harness, directory)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Registry)
    server.daemon_threads = True
    password = secrets.token_hex(24)
    server.expected_auth = "Basic " + base64.b64encode(f"pull-user:{password}".encode()).decode()
    server.authorized, server.challenges = set(), 0
    server.files = {
        f"/v2/test/image/manifests/{digest(manifest)}": (manifest, "application/vnd.oci.image.manifest.v1+json"),
        f"/v2/test/image/blobs/{digest(config)}": (config, "application/vnd.oci.image.config.v1+json"),
        f"/v2/test/image/blobs/{digest(layer)}": (layer, "application/vnd.oci.image.layer.v1.tar+gzip"),
    }
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(harness.directory / "cert.pem", harness.directory / "key.pem")
    server.socket = context.wrap_socket(server.socket, server_side=True)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        harness.request("PUT", "/v1/secrets/oci-password", {"value": password})
        harness.request("PUT", "/v1/secrets/oci-ca", {"value": (harness.directory / "cert.pem").read_text()})
        userdata = "set -eu\n[ \"$IMAGE_VALUE\" = from-oci ]\nprintf 'ready\\n' > /firemage/output/userdata-result\n"
        script = """set -eu
[ "$(ls /sys/class/net)" = lo ]
[ ! -e /firemage/input/firemage/firemage-guest ]
[ "$IMAGE_VALUE" = from-oci ]
[ "$(cat /firemage/output/userdata-result)" = ready ]
printf 'native-private-oci-ok\\n' > /firemage/output/result
"""
        vm = harness.define("native-private-oci", script, userdata=userdata,
            boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw", rootfs={
                "kind": "oci", "image": f"127.0.0.1:{server.server_port}/test/image@{digest(manifest)}",
                "size_mib": 128, "registry": {
                    "auth": {"kind": "basic", "username": "pull-user", "password_secret": "oci-password"},
                    "ca_secret": "oci-ca",
                },
            })
        file_credential = secrets.token_hex(32)
        file_digest = hashlib.sha256(file_credential.encode()).hexdigest()
        harness.request("PUT", "/v1/secrets/guest-file", {"value": file_credential})
        returned = harness.request("GET", f"/v1/vms/{vm}")
        assert password not in json.dumps(returned), "VM response contains registry credentials"
        assert harness.action(vm, "start")["state"] == "running"
        harness.state(vm, "stopped")
        assert harness.output(vm, "exit-code") == b"0\n", harness.console(vm)
        assert harness.output(vm, "result") == b"native-private-oci-ok\n"
        assert server.challenges > 0 and server.authorized == set(server.files), "native pull did not authenticate every registry asset"
        assert not list((harness.data / "vms" / vm).glob(".firemage-oci-*")), "OCI extraction staging leaked"
        assert password not in harness.console(vm), "registry credentials leaked into guest logs"
        edited = dict(returned["spec"], environment={"UPDATED_ENV": "after-stop"},
                      userdata=userdata + '[ "$UPDATED_ENV" = after-stop ]\n')
        assert harness.request("PUT", f"/v1/vms/{vm}", edited)["state"] == "stopped"
        assert harness.action(vm, "refresh")["state"] == "stopped"
        assert returned["spec"]["kind"] == "job", "managed OCI images default to Job"
        try:
            harness.action(vm, "prepare")
        except AssertionError as error:
            assert "Job VMs run only through start" in str(error), error
        else:
            raise AssertionError("Job accepted prepare")
        assert harness.action(vm, "start")["state"] == "running"
        harness.state(vm, "stopped")
        assert harness.output(vm, "exit-code") == b"0\n", harness.console(vm)
        assert harness.output(vm, "result") == b"native-private-oci-ok\n"
        assert [run["number"] for run in harness.runs(vm)] == [2, 1]
        print("PASS stopped environment edit: preserves stopped state, Jobs reject prepare, next run reads updated environment", flush=True)
        rootfs = returned["spec"]["rootfs"]
        verify_web_shell(harness, rootfs)
        no_command_manifest, no_command_config = commandless_fixture(directory, manifest, config)
        server.files.update({
            f"/v2/test/image/manifests/{digest(no_command_manifest)}": (no_command_manifest, "application/vnd.oci.image.manifest.v1+json"),
            f"/v2/test/image/blobs/{digest(no_command_config)}": (no_command_config, "application/vnd.oci.image.config.v1+json"),
        })
        commandless_rootfs = dict(rootfs, image=f"127.0.0.1:{server.server_port}/test/image@{digest(no_command_manifest)}")
        # A commandless image is a Job by default; Jobs reject prepare and the missing command surfaces from start.
        rejected = harness.define("oci-no-command", "exit 99", rootfs=commandless_rootfs)
        try:
            harness.action(rejected, "prepare")
        except AssertionError as error:
            assert "Job VMs run only through start" in str(error), error
        else:
            raise AssertionError("Job accepted prepare")
        try:
            harness.action(rejected, "start")
        except AssertionError as error:
            assert "OCI image has no command" in str(error), error
        else:
            raise AssertionError("commandless OCI image started without an override")
        assert not (harness.data / "vms" / rejected / "rootfs.ext4").exists()
        assert harness.runs(rejected) == [], "a failed base build recorded a run"
        for kind, code in [("job", 7), ("persistent", 0)]:
            # The Job marks its disk on the first run only; a fresh clone must not carry it.
            command = ["/bin/sh", "-c", "set -eu; [ \"$(sha256sum /root/auth.json | cut -d ' ' -f 1)\" = " + file_digest + " ]; [ \"$(stat -c '%a' /root/auth.json)\" = 600 ]; [ \"$(cat /firemage/output/userdata-result)\" = ready ]; printf 'override-ok\\n' > /firemage/output/result; [ -e /firemage/output/marker ] || printf 'first\\n' > /firemage/output/marker; echo FIREMAGE_MAIN_DONE; exit " + str(code)]
            worker = harness.define("oci-" + kind, "exit 99", rootfs=commandless_rootfs if kind == "job" else rootfs,
                boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw", userdata=userdata,
                kind=kind, workload={"command": command},
                secret_attachments=[{"secret": "guest-file", "destination": "/root/auth.json"}])
            harness.action(worker, "start")
            if kind == "persistent":
                wait_for("persistent main completion", lambda: "main program will not restart; guest remains running" in harness.console(worker))
                assert harness.request("GET", f"/v1/vms/{worker}")["state"] == "running"
                harness.action(worker, "stop")
            else:
                harness.state(worker, "stopped")
            if kind == "job":
                first = harness.runs(worker)
                assert len(first) == 1 and first[0]["state"] == "stopped" and first[0]["exit_code"] == code, first
                assert harness.console(worker, first[0]["id"]).count("FIREMAGE_MAIN_DONE") == 1
                assert harness.output(worker, "marker", first[0]["id"]) == b"first\n"
                harness.action(worker, "start")
                harness.state(worker, "stopped")
                runs = harness.runs(worker)
                assert [run["number"] for run in runs] == [2, 1] and all(run["exit_code"] == code for run in runs), runs
                assert harness.console(worker).count("FIREMAGE_MAIN_DONE") == 1, "run logs were not separated"
                assert harness.output(worker, "marker", runs[0]["id"]) == b"first\n", "run 2 did not start from the unchanged base"
                assert harness.output(worker, "result", runs[1]["id"]) == b"override-ok\n"
                assert all(run["disk_bytes"] > 0 for run in runs)
                harness.request("DELETE", f"/v1/vms/{worker}/runs/{runs[1]['id']}")
                assert not (harness.data / "vms" / worker / "runs" / runs[1]["id"]).exists(), "deleted run directory remains"
                assert [run["number"] for run in harness.runs(worker)] == [2]
            assert harness.output(worker, "exit-code") == f"{code}\n".encode(), harness.console(worker)
            assert harness.output(worker, "result") == b"override-ok\n"
            assert file_credential not in json.dumps(harness.request("GET", f"/v1/vms/{worker}"))
        assert server.authorized == set(server.files), "commandless OCI manifest was not pulled"
        print("PASS OCI workload: commandless image override and missing-command rejection, userdata before main, secret files, nonzero Job exit, fresh disk per run with kept history, run deletion, and Persistent", flush=True)
        print("PASS native OCI: private TLS registry, vault authentication, image command/environment, userdata, offline guest", flush=True)
    finally:
        server.shutdown()
        server.server_close()
        thread.join(timeout=5)
