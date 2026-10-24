"""Disposable loopback Garage server and a small dependency-free S3 fixture client."""
import datetime
import hashlib
import hmac
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import time
import urllib.error
import urllib.parse
import urllib.request

from vm.garage_binary import resolve


class Garage:
    def __init__(self, directory, results, binary="/opt/firemage/fixtures/garage"):
        self.directory, self.results = Path(directory), Path(results)
        self.binary = Path(os.environ.get("FIREMAGE_TEST_GARAGE_BIN", binary))
        self.reservations = [socket.socket(), socket.socket()]
        for reservation in self.reservations:
            reservation.bind(("127.0.0.1", 0))
        self.rpc, self.api = [item.getsockname()[1] for item in self.reservations]
        self.endpoint = f"http://127.0.0.1:{self.api}"
        self.access, self.secret = "GK" + secrets.token_hex(16), secrets.token_hex(32)
        self.process, self.log = None, None
        self.opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def policy(self):
        return (f'object_storage = [{{endpoint = "{self.endpoint}", bucket = "files", '
                'prefix = "shared", allow_private = true, allow_http = true, '
                'allow_uncoordinated_writes = true}]\n')

    def start(self):
        self.binary = resolve(self.binary, self.directory.parent / "fixture-bin" / "garage")
        self.directory.mkdir(mode=0o700)
        self.results.mkdir(parents=True, exist_ok=True)
        config = self.directory / "garage.toml"
        config.write_text(
            f'metadata_dir = {json.dumps(str(self.directory / "metadata"))}\n'
            f'data_dir = {json.dumps(str(self.directory / "data"))}\n'
            'db_engine = "sqlite"\nreplication_factor = 1\n'
            f'rpc_bind_addr = "127.0.0.1:{self.rpc}"\nrpc_public_addr = "127.0.0.1:{self.rpc}"\n'
            f'rpc_secret = "{secrets.token_hex(32)}"\n[s3_api]\ns3_region = "garage"\n'
            f'api_bind_addr = "127.0.0.1:{self.api}"\n')
        config.chmod(0o600)
        self.log = (self.results / "vm-garage.log").open("wb")
        for reservation in self.reservations:
            reservation.close()
        env = {key: value for key, value in os.environ.items() if not key.startswith("GARAGE_")}
        env.update(GARAGE_DEFAULT_ACCESS_KEY=self.access, GARAGE_DEFAULT_SECRET_KEY=self.secret,
                   GARAGE_DEFAULT_BUCKET="files", RUST_LOG="warn")
        self.process = subprocess.Popen([self.binary, "-c", config, "server", "--single-node", "--default-bucket"],
            env=env, stdin=subprocess.DEVNULL, stdout=self.log, stderr=self.log)
        deadline = time.monotonic() + 40
        while True:
            assert self.process.poll() is None, "Garage exited; inspect vm-garage.log"
            try:
                self.request("HEAD", "")
                return self
            except (urllib.error.URLError, OSError):
                if time.monotonic() >= deadline:
                    raise AssertionError("Garage did not become ready; inspect vm-garage.log") from None
                time.sleep(0.1)

    def request(self, method, key, body=b""):
        now = datetime.datetime.now(datetime.timezone.utc)
        date, stamp = now.strftime("%Y%m%d"), now.strftime("%Y%m%dT%H%M%SZ")
        path = urllib.parse.quote("/files/" + key, safe="/-_.~")
        digest = hashlib.sha256(body).hexdigest()
        host = f"127.0.0.1:{self.api}"
        signed = "host;x-amz-content-sha256;x-amz-date"
        headers = {"Host": host, "X-Amz-Content-Sha256": digest, "X-Amz-Date": stamp}
        canonical = f"{method}\n{path}\n\nhost:{host}\nx-amz-content-sha256:{digest}\nx-amz-date:{stamp}\n\n{signed}\n{digest}"
        scope = f"{date}/garage/s3/aws4_request"
        signing = ("AWS4" + self.secret).encode()
        for piece in (date, "garage", "s3", "aws4_request"):
            signing = hmac.digest(signing, piece.encode(), "sha256")
        material = f"AWS4-HMAC-SHA256\n{stamp}\n{scope}\n{hashlib.sha256(canonical.encode()).hexdigest()}"
        signature = hmac.new(signing, material.encode(), "sha256").hexdigest()
        headers["Authorization"] = f"AWS4-HMAC-SHA256 Credential={self.access}/{scope}, SignedHeaders={signed}, Signature={signature}"
        request = urllib.request.Request(self.endpoint + path, data=body if method == "PUT" else None,
                                         headers=headers, method=method)
        try:
            with self.opener.open(request, timeout=10) as response:
                return response.read()
        except urllib.error.HTTPError as error:
            if method == "GET" and error.code == 404:
                return None
            raise

    def close(self):
        for reservation in self.reservations:
            reservation.close()
        if self.process is not None and self.process.poll() is None:
            self.process.terminate()
            try:
                self.process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait(timeout=10)
        if self.log:
            self.log.close()
