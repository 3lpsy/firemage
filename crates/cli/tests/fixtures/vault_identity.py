"""Real CLI, HTTPS Vault and confined SSH key import with disposable local state."""

import http.server
import json
import os
import pathlib
import ssl
import subprocess
import sys
import threading


binary = sys.argv[1]
root = pathlib.Path(sys.argv[2])
worker_uid = os.geteuid() or 65534
worker_gid = os.getegid() or 65534


def cli(*args, input=None, ok=True):
    result = subprocess.run(
        [binary, "direct", "-d", str(root / "data"), *args],
        input=input, text=True, capture_output=True, timeout=60,
    )
    if ok and result.returncode:
        raise RuntimeError(" ".join(args) + ": " + result.stderr[-1500:])
    return result


cli("init")
config = root / "data/firemage.toml"
config.write_text(config.read_text().replace(
    "[client]",
    'outbound_private_hosts = ["127.0.0.1"]\n'
    f"[server.credential_workers]\nuid = {worker_uid}\ngid = {worker_gid}\n[client]",
))
subprocess.run(
    ["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
     "-keyout", str(root / "tls.key"), "-out", str(root / "tls.pem"),
     "-days", "1", "-subj", "/CN=localhost",
     "-addext", "subjectAltName=IP:127.0.0.1",
     "-addext", "basicConstraints=critical,CA:FALSE"],
    check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
)
for name in ["first", "second"]:
    subprocess.run(
        ["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", str(root / name)],
        check=True,
    )
state = {"key": (root / "first").read_text(), "denied": False, "reads": 0}


class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        assert self.path == "/v1/secret/data/identity"
        assert self.headers["X-Vault-Token"] == "acceptance-bootstrap"
        state["reads"] += 1
        document = {"errors": ["denied"]} if state["denied"] else {
            "data": {"data": {"private": state["key"]}, "metadata": {"version": 1}}
        }
        body = json.dumps(document).encode()
        self.send_response(403 if state["denied"] else 200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(root / "tls.pem", root / "tls.key")
server.socket = context.wrap_socket(server.socket, server_side=True)
thread = threading.Thread(target=server.serve_forever, daemon=True)
thread.start()
try:
    cli("secret", "set", "bootstrap", "--stdin", input="acceptance-bootstrap")
    cli("secret", "set", "vault-ca", "--stdin", "--no-newline-trim",
        input=(root / "tls.pem").read_text())
    (root / "provider.toml").write_text(f'''name="vault"
[source]
kind="vault-kv"
address="https://127.0.0.1:{server.server_port}"
token_secret="bootstrap"
ca_secret="vault-ca"
cache_ttl_seconds=60
[source.connection.route]
mode="direct"
''')
    cli("credential-provider", "create", "--file", str(root / "provider.toml"))
    (root / "source.json").write_text(json.dumps({
        "provider": "vault", "engine": "v2", "mount": "secret",
        "path": "identity", "field": "private",
    }))
    cli("secret", "source", "ssh-key", str(root / "source.json"))
    assert state["reads"] == 0
    first = json.loads(cli(
        "identity", "import", "--alias", "imported", "--purpose", "ssh_auth",
        "--secret", "ssh-key",
    ).stdout)
    assert state["reads"] == 1
    cli("identity", "public", "imported", "--role", "public-key",
        "--output", str(root / "imported.pub"))
    assert (root / "imported.pub").read_text().split()[:2] == (
        root / "first.pub"
    ).read_text().split()[:2]

    state["key"] = (root / "second").read_text()
    cli("secret", "refresh", "ssh-key")
    unchanged = json.loads(cli("identity", "get", "imported").stdout)
    assert unchanged["active"]["fingerprint"] == first["active"]["fingerprint"]
    rotated = json.loads(cli(
        "identity", "rotate", "imported", "--alias", "imported", "--purpose",
        "ssh_auth", "--secret", "ssh-key",
    ).stdout)
    assert state["reads"] == 2
    assert rotated["active"]["fingerprint"] != first["active"]["fingerprint"]
    assert rotated["active"]["revision"] == 2

    state["denied"] = True
    rejected = cli(
        "identity", "rotate", "imported", "--alias", "imported", "--purpose",
        "ssh_auth", "--secret", "ssh-key", ok=False,
    )
    assert rejected.returncode != 0
    retained = json.loads(cli("identity", "get", "imported").stdout)
    assert retained["active"]["fingerprint"] == rotated["active"]["fingerprint"]
    assert retained["active"]["revision"] == 2
    assert state["key"] not in rejected.stderr + rejected.stdout
    assert state["reads"] == 3
    print("PASS: Vault authoring, confined SSH import, explicit rotation and denied refresh")
    print("Vault reads: 3")
finally:
    server.shutdown()
    server.server_close()
    thread.join()
