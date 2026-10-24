"""Loopback S3 fault fixture and separately labeled pre-staged Garage workloads."""
import base64
import collections
import datetime
import hashlib
import hmac
import http.client
import http.server
import json
from pathlib import Path
import shutil
import socket
import subprocess
import threading
import time
import urllib.parse
import urllib.request
import uuid
from types import SimpleNamespace
from xml.etree import ElementTree as XML
from xml.sax.saxutils import escape

from contract import GARAGE_SHA, clean_environment, digest, stop_group
from fixtures import tree, write_file
from metrics import Sampler
from oracle import encode, snapshot, verify
from scenarios import Phase, roots, validate_reopened
from session import Session


class ObjectStore:
    def __init__(self, root):
        self.root = Path(root)
        self.root.mkdir()
        self.objects, self.uploads = {}, {}
        self.counts = collections.Counter()
        self.lock = threading.RLock()
        self.latency, self.fail_completion = 0, False
        self.access, self.secret, self.bucket = "GK" + "1" * 32, "2" * 64, "files"
        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.store = self
        self.endpoint = f"http://127.0.0.1:{self.server.server_port}"
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()

    def config(self):
        return {"endpoint": self.endpoint, "bucket": self.bucket,
                "access_key": self.access, "secret_key": self.secret}

    def put(self, key, path, metadata=None):
        target = self.root / uuid.uuid4().hex
        shutil.copyfile(path, target)
        old = self.objects.get(key)
        self.objects[key] = {"path": target, "etag": '"' + digest(target) + '"',
                             "metadata": metadata or {}}
        if old:
            old["path"].unlink()

    def close(self):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=10)


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def reply(self, code, body=b"", headers=None):
        if isinstance(body, str):
            body = body.encode()
        self.send_response(code)
        for name, value in (headers or {}).items():
            self.send_header(name, value)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)

    def handle_request(self):
        store = self.server.store
        self.connection.settimeout(30)
        time.sleep(store.latency)
        url = urllib.parse.urlsplit(self.path)
        key = urllib.parse.unquote(url.path).removeprefix("/files/")
        query = dict(urllib.parse.parse_qsl(url.query, keep_blank_values=True))
        size = int(self.headers.get("Content-Length", 0))
        if size < 0 or size > 64 * 1024 * 1024:
            return self.reply(413)
        body = self.rfile.read(size)
        if not self.headers.get("Authorization", "").startswith("AWS4-HMAC-SHA256 ") or self.headers.get("x-amz-content-sha256") != hashlib.sha256(body).hexdigest():
            return self.reply(403)
        with store.lock:
            if "list-type" in query:
                store.counts["LIST"] += 1
                keys = [name for name in sorted(store.objects) if name.startswith(query.get("prefix", ""))
                        and name > query.get("continuation-token", "")]
                selected = keys[:min(int(query.get("max-keys", 1000)), 1000)]
                more = len(keys) > len(selected)
                xml = f"<ListBucketResult><IsTruncated>{str(more).lower()}</IsTruncated>"
                if more:
                    xml += f"<NextContinuationToken>{escape(selected[-1])}</NextContinuationToken>"
                for name in selected:
                    item = store.objects[name]
                    xml += f"<Contents><Key>{escape(name)}</Key><ETag>{escape(item['etag'])}</ETag><Size>{item['path'].stat().st_size}</Size></Contents>"
                return self.reply(200, xml + "</ListBucketResult>")
            if "uploads" in query and self.command == "POST":
                store.counts["MULTIPART_CREATE"] += 1
                identity = uuid.uuid4().hex
                store.uploads[identity] = {"key": key, "parts": {}, "metadata": self.metadata()}
                return self.reply(200, f"<InitiateMultipartUploadResult><UploadId>{identity}</UploadId></InitiateMultipartUploadResult>")
            if "uploadId" in query:
                return self.multipart(store, key, query, body)
            store.counts[self.command] += 1
            if not self.is_conditional(store.objects.get(key)):
                return self.reply(412)
            if self.command == "PUT":
                temporary = store.root / uuid.uuid4().hex
                temporary.write_bytes(body)
                store.put(key, temporary, self.metadata())
                temporary.unlink()
                return self.reply(200, headers={"ETag": store.objects[key]["etag"]})
            if self.command == "DELETE":
                item = store.objects.pop(key, None)
                if item:
                    item["path"].unlink()
                return self.reply(204)
            item = store.objects.get(key)
            if item is None:
                return self.reply(404)
            if self.command in ("GET", "HEAD"):
                self.send_response(200)
                for name, value in {"ETag": item["etag"], **item["metadata"]}.items():
                    self.send_header(name, value)
                self.send_header("Content-Length", str(item["path"].stat().st_size))
                self.end_headers()
                if self.command == "GET":
                    with item["path"].open("rb") as source:
                        shutil.copyfileobj(source, self.wfile, 65536)
                return
            return self.reply(400)

    def metadata(self):
        return {key.lower(): value for key, value in self.headers.items() if key.lower().startswith("x-amz-meta-")}

    def is_conditional(self, item):
        if self.headers.get("If-None-Match") == "*" and item is not None:
            return False
        return "If-Match" not in self.headers or item is not None and self.headers["If-Match"] == item["etag"]

    def multipart(self, store, key, query, body):
        identity = query["uploadId"]
        upload = store.uploads.get(identity)
        if upload is None or upload["key"] != key:
            return self.reply(404)
        if self.command == "DELETE":
            store.counts["MULTIPART_ABORT"] += 1
            for path in upload["parts"].values():
                path.unlink()
            del store.uploads[identity]
            return self.reply(204)
        if self.command == "PUT":
            store.counts["MULTIPART_PART"] += 1
            number = int(query["partNumber"])
            target = store.root / uuid.uuid4().hex
            target.write_bytes(body)
            previous = upload["parts"].get(number)
            if previous:
                previous.unlink()
            upload["parts"][number] = target
            return self.reply(200, headers={"ETag": '"' + digest(target) + '"'})
        if self.command == "POST":
            store.counts["MULTIPART_COMPLETE"] += 1
            if store.fail_completion:
                return self.reply(500, "<Error><Code>InternalError</Code></Error>")
            if not self.is_conditional(store.objects.get(key)):
                return self.reply(412)
            parts = XML.fromstring(body).findall(".//Part")
            numbers = [int(part.findtext("PartNumber")) for part in parts]
            if numbers != sorted(upload["parts"]) or any(
                part.findtext("ETag") != '"' + digest(upload["parts"][number]) + '"'
                for part, number in zip(parts, numbers)):
                return self.reply(400)
            target = store.root / uuid.uuid4().hex
            with target.open("wb") as output:
                for number in numbers:
                    with upload["parts"][number].open("rb") as source:
                        shutil.copyfileobj(source, output, 65536)
            store.put(key, target, upload["metadata"])
            target.unlink()
            for path in upload["parts"].values():
                path.unlink()
            del store.uploads[identity]
            tag = escape(store.objects[key]["etag"])
            return self.reply(200, f"<CompleteMultipartUploadResult><ETag>{tag}</ETag></CompleteMultipartUploadResult>")
        return self.reply(400)

    do_GET = do_HEAD = do_PUT = do_DELETE = do_POST = handle_request


def object_oracle(store, expected):
    actual = {}
    for key, item in store.objects.items():
        if key.startswith(".firemage-mount/"):
            continue
        metadata = item["metadata"]
        if "x-amz-meta-firemage-entry" in metadata:
            entry = json.loads(base64.b64decode(metadata["x-amz-meta-firemage-entry"], validate=True))
        elif "x-amz-meta-firemage-entry-ref" in metadata:
            sha = metadata["x-amz-meta-firemage-entry-ref"]
            matches = [value for name, value in store.objects.items() if name.endswith("/metadata/" + sha)]
            if len(matches) != 1 or digest(matches[0]["path"]) != sha:
                raise AssertionError("invalid object metadata reference")
            entry = json.loads(matches[0]["path"].read_text())
        else:
            entry = {"kind": {"kind": "file"}, "mode": 0o644, "xattrs": {}}
        kind = entry["kind"]["kind"]
        record = {"kind": kind, "mode": entry["mode"], "xattrs": {
            name: encode(bytes(value)) for name, value in entry.get("xattrs", {}).items()}}
        if kind == "file":
            record.update(size=item["path"].stat().st_size, sha256=digest(item["path"]))
        elif kind == "symlink":
            record["target"] = encode(item["path"].read_bytes())
        actual[encode(key.rstrip("/").encode())] = record
        parent = Path(key.rstrip("/")).parent
        while str(parent) != ".":
            actual.setdefault(encode(str(parent).encode()), {"kind": "directory", "mode": 0o755, "xattrs": {}})
            parent = parent.parent
    if actual != expected:
        from oracle import mismatch
        raise AssertionError(f"independent S3 body/metadata oracle: {mismatch(expected, actual)}")
    if store.uploads:
        raise AssertionError("orphan multipart uploads remain")


def run_objects(binary, case, root, log, fixtures):
    if case.variant == "garage":
        return run_garage(binary, case, root, log, fixtures)
    source, guests = roots(root, 1)
    upload = case.variant in ("multipart", "failed-completion", "revoke")
    active = guests[0] if upload else source
    tree(active, 1 if upload else case.count, 16 * 1024 * 1024 if upload else case.size)
    expected = snapshot(active)
    store = ObjectStore(root / "object-store")
    try:
        if not upload:
            for path in source.rglob("*"):
                if path.is_file():
                    store.put(path.relative_to(source).as_posix(), path)
        config = case.config(root)
        config.update(direction="vm-to-host" if upload else "host-to-vm", object_source=store.config())
        with Session(binary, config, log) as session:
            store.counts.clear()
            if case.variant == "metadata-latency":
                store.latency = 0.025
            if case.variant == "failed-completion":
                store.fail_completion = True
            revoke = {"revoke_after_ms": 5} if case.variant == "revoke" else {}
            recovering = case.variant in ("revoke", "failed-completion")
            samples, warm_indices = [], []
            phase = Phase(samples)
            phase.sync(session, allow_error=recovering, **revoke)
            before_recovery = dict(store.counts)
            if recovering:
                if samples[-1]["probe"]["ok"]:
                    raise AssertionError("injected S3 failure was not observed")
                if case.variant == "failed-completion" and store.uploads:
                    raise AssertionError("failed S3 operation retained multipart uploads")
                store.fail_completion = False
                if case.variant == "revoke":
                    session.request("disconnect_source")
                    session.request("restore_source")
                    if store.uploads:
                        raise AssertionError("reauthorized S3 recovery retained orphan multipart uploads")
                session.request("reopen")
                phase = Phase(samples)
                phase.sync(session)
            if case.variant == "warm":
                for _ in range(5):
                    warm_indices.append(len(samples))
                    phase.sync(session)
            def check():
                verify(guests[0], expected)
                object_oracle(store, expected)
            phase.check(check)
            convergence = phase.finish()
            if case.variant in ("multipart", "failed-completion"):
                if not all(before_recovery.get(name, 0) > 0 for name in ("MULTIPART_CREATE", "MULTIPART_PART", "MULTIPART_COMPLETE")):
                    raise AssertionError("multipart workload did not reach its required request boundaries")
                if case.variant == "failed-completion" and before_recovery.get("MULTIPART_ABORT", 0) == 0:
                    raise AssertionError("failed multipart completion did not exercise abort cleanup")
            reopened = validate_reopened(session, samples, (0,), check)
            return {"timing_schema": "convergence-v1", "samples": samples,
                    "initial_sync_wall_ns": samples[0]["wall_ns"], "first_correct_visibility_ns": None,
                    "recovery_convergence" if recovering else "initial_convergence": convergence,
                    "post_reopen_validation": reopened, "warm_sample_indices": warm_indices,
                    "request_counts": dict(store.counts), "requests_before_recovery": before_recovery,
                    "revocation_scope": "generic in-flight RequestAuthorizer revocation; multipart phase not guaranteed" if case.variant == "revoke" else None,
                    "multipart_revocation_observed": None,
                    "fixture_latency_ms": store.latency * 1000,
                    "backend": "loopback development fixture; filesystem buffered storage",
                    "fixture_thread_cpu_ns": None, "payload_bytes": sum(item.get("size", 0) for item in expected.values())}
    finally:
        store.close()


def signed_request(endpoint, access, secret, method, key="", query=""):
    now = datetime.datetime.now(datetime.timezone.utc)
    date, stamp = now.strftime("%Y%m%d"), now.strftime("%Y%m%dT%H%M%SZ")
    path = urllib.parse.quote("/files/" + key, safe="/-_.~")
    host = urllib.parse.urlsplit(endpoint).netloc
    sha = hashlib.sha256(b"").hexdigest()
    signed = "host;x-amz-content-sha256;x-amz-date"
    canonical = f"{method}\n{path}\n{query}\nhost:{host}\nx-amz-content-sha256:{sha}\nx-amz-date:{stamp}\n\n{signed}\n{sha}"
    scope = f"{date}/garage/s3/aws4_request"
    signing = ("AWS4" + secret).encode()
    for value in (date, "garage", "s3", "aws4_request"):
        signing = hmac.digest(signing, value.encode(), "sha256")
    material = f"AWS4-HMAC-SHA256\n{stamp}\n{scope}\n{hashlib.sha256(canonical.encode()).hexdigest()}"
    signature = hmac.new(signing, material.encode(), "sha256").hexdigest()
    headers = {"Host": host, "X-Amz-Content-Sha256": sha, "X-Amz-Date": stamp,
               "Authorization": f"AWS4-HMAC-SHA256 Credential={access}/{scope}, SignedHeaders={signed}, Signature={signature}"}
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(urllib.request.Request(endpoint + path + ("?" + query if query else ""),
                     method=method, headers=headers), timeout=30) as response:
        return response.read(64 * 1024 * 1024), dict(response.headers)


class CountingProxy(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def forward(self):
        self.connection.settimeout(30)
        query = dict(urllib.parse.parse_qsl(urllib.parse.urlsplit(self.path).query, keep_blank_values=True))
        label = self.command
        if "list-type" in query:
            label = "LIST"
        elif "uploads" in query and self.command == "POST":
            label = "MULTIPART_CREATE"
        elif "uploadId" in query:
            label = {"PUT": "MULTIPART_PART", "POST": "MULTIPART_COMPLETE", "DELETE": "MULTIPART_ABORT"}.get(self.command, label)
        with self.server.count_lock:
            self.server.counts[label] += 1
        length = int(self.headers.get("Content-Length", 0))
        if not 0 <= length <= 64 * 1024 * 1024:
            self.send_error(413)
            return
        body = self.rfile.read(length)
        upstream = http.client.HTTPConnection("127.0.0.1", self.server.upstream_port, timeout=30)
        try:
            upstream.request(self.command, self.path, body, dict(self.headers))
            response = upstream.getresponse()
            payload = response.read(64 * 1024 * 1024 + 1)
            if len(payload) > 64 * 1024 * 1024:
                raise RuntimeError("Garage proxy response exceeds fixture budget")
            self.send_response(response.status)
            for name, value in response.getheaders():
                if name.lower() not in ("transfer-encoding", "connection", "content-length"):
                    self.send_header(name, value)
            size = response.getheader("Content-Length", "0") if self.command == "HEAD" else str(len(payload))
            self.send_header("Content-Length", size)
            self.end_headers()
            if self.command != "HEAD":
                self.wfile.write(payload)
        finally:
            upstream.close()

    do_GET = do_HEAD = do_PUT = do_DELETE = do_POST = forward


def verify_garage(endpoint, access, secret, root, expected):
    directory = root / "object-oracle"
    directory.mkdir(exist_ok=True)
    body, _ = signed_request(endpoint, access, secret, "GET", query="list-type=2&max-keys=1000")
    document = XML.fromstring(body)
    if any(item.tag.endswith("IsTruncated") and item.text == "true" for item in document.iter()):
        raise AssertionError("Garage oracle listing exceeded the declared small corpus")
    keys = [item.text for item in document.iter() if item.tag.rsplit("}", 1)[-1] == "Key"]
    objects = {}
    for number, key in enumerate(keys):
        content, headers = signed_request(endpoint, access, secret, "GET", key)
        path = directory / str(number)
        path.write_bytes(content)
        objects[key] = {"path": path, "metadata": {name.lower(): value for name, value in headers.items()
                                                  if name.lower().startswith("x-amz-meta-")}}
    listing, _ = signed_request(endpoint, access, secret, "GET", query="uploads=")
    uploads = [item for item in XML.fromstring(listing).iter() if item.tag.rsplit("}", 1)[-1] == "Upload"]
    object_oracle(SimpleNamespace(objects=objects, uploads=uploads), expected)


def run_garage(binary, case, root, log, fixtures):
    executable = Path(fixtures) / "garage"
    if digest(executable) != GARAGE_SHA:
        raise AssertionError("Garage binary differs from pinned fixture")
    reservations = [socket.socket(), socket.socket()]
    for sock in reservations:
        sock.bind(("127.0.0.1", 0))
    rpc, api = [sock.getsockname()[1] for sock in reservations]
    directory = root / "garage"
    directory.mkdir()
    config_path = directory / "garage.toml"
    config_path.write_text(f'metadata_dir = "{directory}/metadata"\ndata_dir = "{directory}/data"\n'
        f'db_engine = "sqlite"\nreplication_factor = 1\nrpc_bind_addr = "127.0.0.1:{rpc}"\n'
        f'rpc_public_addr = "127.0.0.1:{rpc}"\nrpc_secret = "{"a" * 64}"\n'
        f'[s3_api]\ns3_region = "garage"\napi_bind_addr = "127.0.0.1:{api}"\n')
    access, secret, endpoint = "GK" + "1" * 32, "2" * 64, f"http://127.0.0.1:{api}"
    env = dict(clean_environment(), GARAGE_DEFAULT_ACCESS_KEY=access, GARAGE_DEFAULT_SECRET_KEY=secret,
               GARAGE_DEFAULT_BUCKET="files")
    for sock in reservations:
        sock.close()
    with open(str(log) + ".garage", "wb") as output:
        process = subprocess.Popen([str(executable), "-c", str(config_path), "server", "--single-node", "--default-bucket"],
                                   env=env, stdout=output, stderr=output, start_new_session=True)
        proxy = http.server.ThreadingHTTPServer(("127.0.0.1", 0), CountingProxy)
        proxy.upstream_port, proxy.counts, proxy.count_lock = api, collections.Counter(), threading.Lock()
        proxy_thread = threading.Thread(target=proxy.serve_forever, daemon=True)
        proxy_thread.start()
        try:
            deadline = time.monotonic() + 40
            while True:
                try:
                    signed_request(endpoint, access, secret, "HEAD")
                    break
                except OSError:
                    if time.monotonic() > deadline or process.poll() is not None:
                        raise RuntimeError("pre-staged Garage failed to become ready")
                    time.sleep(0.1)
            source, guests = roots(root, 1)
            tree(guests[0], case.count, case.size)
            expected = snapshot(guests[0])
            config = case.config(root)
            endpoint = f"http://127.0.0.1:{proxy.server_port}"
            config.update(direction="vm-to-host", object_source={"endpoint": endpoint, "bucket": "files",
                          "access_key": access, "secret_key": secret})
            with Session(binary, config, log) as session:
                proxy.counts.clear()
                sampler = Sampler([{"pid": process.pid, "role": "garage"}])
                samples = []
                phase = Phase(samples)
                try:
                    phase.sync(session)
                finally:
                    backend_processes = sampler.finish()
                request_counts = dict(proxy.counts)
                check = lambda: verify_garage(endpoint, access, secret, root, expected)
                phase.check(check)
                convergence = phase.finish()
                reopened = validate_reopened(session, samples, (0,), check)
                return {"timing_schema": "convergence-v1", "samples": samples,
                        "initial_sync_wall_ns": samples[0]["wall_ns"], "initial_convergence": convergence,
                        "post_reopen_validation": reopened, "first_correct_visibility_ns": None,
                        "backend_processes": backend_processes,
                        "backend": "Garage 2.3.0 through loopback counting proxy", "request_counts": request_counts,
                        "counter_scope": "first completed synchronization; excludes setup and oracle requests",
                        "proxy_thread_cpu_ns": None}
        finally:
            proxy.shutdown()
            proxy.server_close()
            proxy_thread.join(timeout=10)
            stop_group(process)
