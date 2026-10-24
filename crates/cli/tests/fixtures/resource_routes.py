"""Real direct CLI and server API resource transfers against local HTTPS fixtures."""

import hashlib
import http.client
import json
import os
import pathlib
import socket
import subprocess
import sys
import time

from resource_origin import servers

binary, directory, database, token = sys.argv[1:]
root = pathlib.Path(directory)
origin, proxy, observed = servers(root)
environment = dict(os.environ, SSL_CERT_FILE=str(root / "origin.pem"))
environment.pop("SSL_CERT_DIR", None)
environment.pop("RUST_MIN_STACK", None)
fake_vmm = pathlib.Path(__file__).resolve().parents[3] / "runtime/tests/fixtures/oneshot_vmm.py"
daemon = None


def command(args, stdin=None, ok=True, env=environment):
    result = subprocess.run([binary, *args], input=stdin, text=True, capture_output=True, timeout=60, env=env)
    if ok and result.returncode:
        displayed = ["<fixture-token>" if value == token else value for value in args]
        raise AssertionError(f"{displayed}: {result.stdout}\n{result.stderr}")
    return result


def reset():
    observed["requests"].clear()
    observed["connects"].clear()


def toml_value(value):
    if isinstance(value, dict):
        return "{" + ",".join(f"{key}={toml_value(item)}" for key, item in value.items()) + "}"
    if isinstance(value, list):
        return "[" + ",".join(toml_value(item) for item in value) + "]"
    return json.dumps(value)


def write_spec(path, value):
    path.write_text("\n".join(f"{key}={toml_value(item)}" for key, item in value.items()) + "\n")


def source(path, route):
    return {"kind": "remote", "url": f"https://127.0.0.1:{origin.server_port}{path}",
        "sha256": hashlib.sha256(("resource:" + path).encode()).hexdigest(), "connection": route}


class Api(http.client.HTTPConnection):
    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.connect(str(root / "api.sock"))


def api(method, path, body):
    connection = Api("localhost", timeout=60)
    connection.request(method, path, json.dumps(body), {"Authorization": "Bearer " + token, "Content-Type": "application/json"})
    response = connection.getresponse()
    data = response.read()
    assert response.status < 300, (response.status, data)
    connection.close()
    return json.loads(data) if data else None


try:
    for mode in ["direct", "remote"]:
        data = root / mode
        data.mkdir()
        if mode == "direct":
            command(["direct", "-d", str(data), "init"])
        config = root / f"{mode}.toml"
        config.write_text(f'''[server]
data_dir={json.dumps(str(data))}
kernel_dir={json.dumps(str(data / "kernels"))}
asset_dir={json.dumps(str(data / "assets/files"))}
database={json.dumps(database if mode == "remote" else "sqlite://" + str(data / "firemage.db") + "?mode=rwc")}
outbound_private_hosts=["127.0.0.1"]
allow_trusted_vms=true
firecracker="/usr/bin/python3"
firecracker_args=[{json.dumps(str(fake_vmm))},"--reject-start"]
''')
        if mode == "direct":
            (data / "firemage.toml").write_text(config.read_text())
            prefix = ["-c", str(config), "direct", "-d", str(data)]
        else:
            daemon_log = open(root / "server.log", "w+")
            daemon = subprocess.Popen([binary, "-c", str(config), "serve", "--unix-socket", str(root / "api.sock")], env=environment, stdout=daemon_log, stderr=daemon_log)
            for _ in range(200):
                if (root / "api.sock").exists():
                    break
                if daemon.poll() is not None:
                    daemon_log.seek(0)
                    raise AssertionError(daemon_log.read())
                time.sleep(0.05)
            prefix = ["--client-socket", str(root / "api.sock"), "--apitoken", token]

        def cli(*args, **kwargs):
            return command([*prefix, *args], **kwargs)

        def materialize(vm):
            if mode == "direct":
                result = cli("vm", "start", vm["id"], ok=False)
                assert result.returncode and "fixture rejected start" in result.stderr, result.stderr
            else:
                cli("vm", "prepare", vm["id"])

        proxy_row = json.loads(cli("upstream-proxy", "create", "--alias", "resource-proxy", "--endpoint", f"http://127.0.0.1:{proxy.server_address[1]}", "--dns", "server").stdout)
        routed = {"route": {"mode": "proxy", "proxy": proxy_row["id"]}, "dns": "server"}
        direct = {"route": {"mode": "direct"}, "dns": "server"}
        reset()
        kernel_url = source("/kernel", routed)["url"]
        if mode == "direct":
            invalid_trust = dict(environment, SSL_CERT_FILE=str(root / "missing-ca.pem"))
            assert cli("kernel", "import", "untrusted", kernel_url, "--alias", "untrusted", ok=False, env=invalid_trust).returncode
            assert not observed["requests"]
            reset()
        cli("kernel", "import", "kernel", kernel_url, "--alias", "kernel", "--proxy", proxy_row["id"])
        cli("kernel", "import", "kernel", kernel_url, "--alias", "kernel", "--proxy", proxy_row["id"], "--replace")
        assert observed["requests"] == [("GET", "/kernel")] * 2
        assert len(observed["connects"]) == 2
        reset()
        asset = json.loads(cli("asset", "import", source("/asset", routed)["url"], "--alias", "asset", "--filename", "input", "--proxy", proxy_row["id"]).stdout)
        cli("asset", "import", source("/replacement", routed)["url"], "--alias", "asset", "--filename", "input", "--proxy", proxy_row["id"], "--replace")
        assert observed["requests"] == [("GET", "/asset"), ("GET", "/replacement")]
        assert len(observed["connects"]) == 2
        assert json.loads(cli("asset", "get", asset["id"]).stdout)["sha256"] == hashlib.sha256(b"resource:/replacement").hexdigest()
        if mode == "remote":
            reset()
            api("POST", "/v1/kernels/import", {"name": "api-kernel", "alias": "api-kernel", "url": source("/api-kernel", direct)["url"], "connection": direct})
            api("POST", "/v1/assets/import", {"alias": "api-asset", "filename": "input", "url": source("/api-asset", direct)["url"], "connection": direct})
            assert observed["requests"] == [("GET", "/api-kernel"), ("GET", "/api-asset")]
            assert not observed["connects"]
        reset()
        document = root / f"{mode}-vm.json"
        spec = {"name": "remote-resources", "kind": "persistent", "security": {"mode": "trusted"}, "kernel": {"kind": "kernel", "name": "kernel"},
            "rootfs": source("/rootfs", routed), "initrd": source("/initrd", direct),
            "drives": [{"id": "data", "asset": source("/drive", routed)}]}
        document = document.with_suffix(".toml")
        write_spec(document, spec)
        vm = json.loads(cli("vm", "create", "--file", str(document)).stdout)
        materialize(vm)
        assert sorted(observed["requests"]) == sorted([("GET", path) for path in ["/rootfs", "/initrd", "/drive"]])
        assert len(observed["connects"]) == 2
        for filename, path in [("rootfs.ext4", "/rootfs"), ("initrd", "/initrd"), ("drive-data.img", "/drive")]:
            assert (data / "vms" / vm["id"] / filename).read_bytes() == ("resource:" + path).encode()
        cli("vm", "stop", vm["id"])
        cli("secret", "set", "registry-password", "--stdin", stdin="secret")
        for repository, repeat in [("public", False), ("private", False), ("private", True)]:
            reset()
            name = repository + ("-cached" if repeat else "")
            oci = {"kind": "oci", "image": f"127.0.0.1:{origin.server_port}/{repository}/image:latest",
                "size_mib": 16, "connection": routed}
            if repository == "private":
                oci["registry"] = {"auth": {"kind": "basic", "username": "robot", "password_secret": "registry-password"}}
            write_spec(document, {"name": name, "kind": "persistent", "security": {"mode": "trusted"},
                "kernel": {"kind": "kernel", "name": "kernel"}, "rootfs": oci})
            vm = json.loads(cli("vm", "create", "--file", str(document)).stdout)
            materialize(vm)
            assert len(observed["connects"]) == len(observed["requests"])
            assert observed["requests"]
            if repeat:
                assert [method for method, _ in observed["requests"]] == ["HEAD", "HEAD"]
            else:
                assert any("/blobs/" in path for _, path in observed["requests"])
            assert (data / "vms" / vm["id"] / "rootfs.ext4").stat().st_size == 16 << 20
            cli("vm", "stop", vm["id"])
        reset()
        observed["denied"] = True
        assert cli("asset", "import", source("/denied", routed)["url"], "--alias", "denied", "--filename", "input", "--proxy", proxy_row["id"], ok=False).returncode
        assert not observed["requests"] and observed["connects"]
        observed["denied"] = False
        print(f"PASS {mode} resource transfers", flush=True)
finally:
    if daemon is not None:
        daemon.terminate()
        try:
            daemon.wait(timeout=15)
        except subprocess.TimeoutExpired:
            daemon.kill()
            daemon.wait()
    origin.shutdown()
    proxy.shutdown()
