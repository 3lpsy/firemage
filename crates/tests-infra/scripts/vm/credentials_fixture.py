"""Generated public/private fixtures and private guest tools for credential acceptance."""
import contextlib
import http.server
import os
from pathlib import Path
import shutil
import secrets
import socket
import ssl
import subprocess
import threading

from .egress import Upstream
from .fixture import ensure_directories, inode_metadata, write_commands
from .harness import wait_for
from .service_maps_fixture import _libraries, free_port, guest_disk


def command(*args):
    return subprocess.run(list(map(str, args)), check=True, capture_output=True, timeout=30)


def guest_tools(harness):
    disk = harness.directory / "credentials-rootfs.ext4"
    shutil.copyfile(guest_disk(harness), disk)
    root = Path("/opt/credentials-tools")
    copies, libraries = [], set()
    for name in ("git", "ssh", "ssh-keygen", "curl"):
        binary = Path(shutil.which(name) or f"/usr/bin/{name}").resolve()
        assert binary.is_file(), f"credential fixture requires {name}"
        copies.append((binary, root / name))
        libraries.update(_libraries(binary))
        wrapper = harness.directory / f"credentials-{name}"
        wrapper.write_text(f'#!/bin/sh\nexec {root}/loader --inhibit-cache --library-path {root}/lib {root}/{name} "$@"\n')
        copies.append((wrapper, Path("/usr/bin") / name))
    loaders = [source for source in libraries if source.name.startswith("ld-linux-")]
    assert len(loaders) == 1, loaders
    copies.append((loaders[0].resolve(), root / "loader"))
    copies.extend((source.resolve(), root / "lib" / source.name) for source in sorted(libraries))
    ensure_directories(disk, {parent for _, target in copies for parent in target.parents})
    commands = []
    for source, target in copies:
        assert not any(char in str(source) for char in '\n\r" ')
        commands += [f"rm {target}", f"write {source} {target}", f"set_inode_field {target} mode 0100755"]
    write_commands(disk, commands)
    records = inode_metadata(disk, [target for _, target in copies])
    for source, target in copies:
        assert records[str(target)]["size"] == source.stat().st_size, target
    return disk


class Origin(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        certificate = self.connection.getpeercert()
        assert certificate, "HTTPS origin received no client certificate"
        self.server.presented.append(certificate)
        body = b"FIREMAGE_MTLS_OK\n"
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


class Fixture:
    def __init__(self, harness):
        self.harness = harness
        self.directory = harness.directory / "credentials"
        self.directory.mkdir(mode=0o700)
        self.sshd = self.tls = self.thread = self.log = None
        self.proxy = self.proxy_thread = None
        self.ssh_port = free_port()
        self.user = f"fmcred{os.getpid()}"
        self.account_created = False

    def path(self, name):
        return self.directory / name

    def __enter__(self):
        try:
            for name in ("host", "login", "signing"):
                command("ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", self.path(name))
            self._certificates()
            self._ssh()
            self.proxy = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Upstream)
            self.proxy.daemon_threads = True
            self.proxy.targets, self.proxy.seen = {f"127.0.0.1:{self.ssh_port}"}, []
            self.proxy_thread = threading.Thread(target=self.proxy.serve_forever, daemon=True)
            self.proxy_thread.start()
            self.tls = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Origin)
            self.tls.daemon_threads = True
            self.tls.presented = []
            context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            context.load_cert_chain(self.path("server.pem"), self.path("server.key"))
            context.load_verify_locations(self.path("ca.pem"))
            context.verify_mode = ssl.CERT_REQUIRED
            self.tls.socket = context.wrap_socket(self.tls.socket, server_side=True)
            self.thread = threading.Thread(target=self.tls.serve_forever, daemon=True)
            self.thread.start()
            return self
        except BaseException:
            self.__exit__(None, None, None)
            raise

    def _certificates(self):
        command("openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
                "-subj", "/CN=Firemage credential fixture CA", "-addext", "basicConstraints=critical,CA:TRUE",
                "-addext", "keyUsage=critical,keyCertSign,cRLSign", "-keyout", self.path("ca.key"), "-out", self.path("ca.pem"))
        for name, purpose in (("server", "serverAuth"), ("client", "clientAuth")):
            command("openssl", "req", "-new", "-newkey", "rsa:2048", "-nodes", "-subj", f"/CN={name}",
                    "-keyout", self.path(f"{name}.key"), "-out", self.path(f"{name}.csr"))
            extension = self.path(f"{name}.ext")
            extension.write_text("basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\n"
                                 f"extendedKeyUsage={purpose}\nsubjectAltName=IP:127.0.0.1\n")
            command("openssl", "x509", "-req", "-in", self.path(f"{name}.csr"), "-CA", self.path("ca.pem"),
                    "-CAkey", self.path("ca.key"), "-CAcreateserial", "-days", "1", "-extfile", extension,
                    "-out", self.path(f"{name}.pem"))

    def _ssh(self):
        binary = Path(shutil.which("sshd") or "/usr/sbin/sshd").resolve()
        assert binary.is_file(), "credential fixture requires openssh-server"
        Path("/run/sshd").mkdir(mode=0o755, exist_ok=True)
        password = subprocess.run(["openssl", "passwd", "-6", "-stdin"], input=secrets.token_hex(32).encode(),
                                  capture_output=True, check=True, timeout=10).stdout.decode().strip()
        command("useradd", "--system", "--no-create-home", "--home-dir", "/tmp", "--shell", "/bin/sh",
                "--password", password, self.user)
        self.account_created = True
        config = self.path("sshd_config")
        config.write_text(f"ListenAddress 0.0.0.0\nPort {self.ssh_port}\nHostKey {self.path('host')}\n"
                          f"PidFile {self.path('sshd.pid')}\nAuthorizedKeysFile none\n"
                          f"AuthorizedKeysCommand /bin/cat {self.path('login.pub')}\nAuthorizedKeysCommandUser root\n"
                          "StrictModes no\nPermitRootLogin yes\nPasswordAuthentication no\nKbdInteractiveAuthentication no\n"
                          f"UsePAM no\nAllowUsers {self.user}\nLogLevel VERBOSE\n")
        command(binary, "-t", "-f", config)
        self.log = (self.harness.results / "credentials-sshd.log").open("wb")
        self.sshd = subprocess.Popen([str(binary), "-D", "-e", "-f", str(config)], stdout=self.log, stderr=self.log)
        def ready():
            assert self.sshd.poll() is None, "credential fixture sshd exited"
            with contextlib.suppress(OSError):
                with socket.create_connection(("127.0.0.1", self.ssh_port), timeout=1):
                    return True
        wait_for("credential fixture SSH server", ready, 10)

    def __exit__(self, *_):
        if self.proxy:
            self.proxy.shutdown()
            self.proxy.server_close()
        if self.proxy_thread:
            self.proxy_thread.join(timeout=5)
        if self.tls:
            self.tls.shutdown()
            self.tls.server_close()
        if self.thread:
            self.thread.join(timeout=5)
        if self.sshd:
            self.sshd.terminate()
            try:
                self.sshd.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.sshd.kill()
                self.sshd.wait(timeout=5)
        if self.log:
            self.log.close()
        if self.account_created:
            command("userdel", self.user)
