"""Build a private Python-capable guest disk and imported TLS test identities."""
from pathlib import Path
import hashlib
import re
import shutil
import socket
import ssl
import subprocess
import sys
import sysconfig
import zipfile

from .fixture import ensure_directories


def policy(harness):
    # No cgroup_parent: Firemage derives <jailer parent>-services, creates it and enables controllers.
    parent = Path("/sys/fs/cgroup") / (harness.cgroup_parent + "-services")
    available = set((parent.parent / "cgroup.controllers").read_text().split())
    assert {"cpu", "memory", "pids"} <= available, "service acceptance needs cgroup controllers"
    harness.service_cgroup = parent
    return (f'enabled = true\nworker_uid = {harness.uid_base}\nworker_gid = {harness.uid_base}\n'
            'grants = [{addresses=["127.0.0.1/32"],ports=[{first=1024,last=65535}],'
            'modes=["tcp","udp","tls-stream","tls-passthrough","http"],allow_udp=true,allow_insecure_tls=true}]\n'
            '[limits]\nmax_udp_datagram_bytes=65507\n'
            '[worker_limits]\nrequire_cgroup=true\nmemory_mib=256\ncpu_percent=100\npids_max=16\n')


_USED_PORTS = set()

def free_port(udp=False):
    for _ in range(100):
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM if udp else socket.SOCK_STREAM) as reservation:
            reservation.bind(("127.0.0.1", 0))
            port = reservation.getsockname()[1]
            if port not in _USED_PORTS:
                _USED_PORTS.add(port)
                return port
    raise AssertionError("could not allocate distinct service fixture ports")


def _libraries(binary):
    result = subprocess.run(["ldd", str(binary)], capture_output=True, text=True, timeout=10)
    assert result.returncode == 0 and "not found" not in result.stdout, result.stdout + result.stderr
    return {Path(value) for value in re.findall(r"(/[^\s()]+)", result.stdout)}


def guest_disk(harness):
    destination = harness.directory / "services-rootfs.ext4"
    if destination.exists():
        return destination
    shutil.copyfile(harness.rootfs, destination)
    with destination.open("r+b") as disk:
        disk.truncate(256 * 1024 * 1024)
    check = subprocess.run(["e2fsck", "-f", "-y", str(destination)], capture_output=True, timeout=60)
    assert check.returncode in (0, 1), check.stderr
    subprocess.run(["resize2fs", str(destination)], check=True, capture_output=True, timeout=60)
    copies = _python_files(harness)
    directories = {parent for _, target in copies for parent in target.parents if parent != Path("/")}
    ensure_directories(destination, directories)
    commands = []
    for source, target in copies:
        assert not any(character in str(source) for character in '\n\r" '), "unsafe fixture source path"
        commands.extend([f"rm {target}", f"write {source} {target}", f"set_inode_field {target} mode 0100755"])
    batch = destination.with_suffix(".debugfs")
    batch.write_text("\n".join(commands) + "\n")
    subprocess.run(["debugfs", "-w", "-f", str(batch), str(destination)], check=True, capture_output=True, timeout=60)
    batch.write_text("".join(f"stat {target}\n" for _, target in copies))
    result = subprocess.run(["debugfs", "-f", str(batch), str(destination)], check=True, capture_output=True, text=True, timeout=30)
    records = re.split(r"debugfs:\s+stat\s+", result.stdout)[1:]
    metadata = {record.splitlines()[0].strip(): record for record in records}
    for source, target in copies:
        record = metadata.get(str(target), "")
        size = re.search(r"\bSize:\s+(\d+)", record)
        assert ("Type: regular" in record and re.search(r"Mode:\s+0755\b", record)
                and size and int(size[1]) == source.stat().st_size), (
            f"incomplete service fixture file {target}: {record} {result.stderr}")
    return destination


def _python_files(harness):
    """Keep host glibc dependencies separate from the guest's musl libraries."""
    stdlib = Path(sysconfig.get_path("stdlib"))
    archive = harness.directory / "service-python.zip"
    with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_STORED) as output:
        for source in sorted(stdlib.rglob("*.py")):
            relative = source.relative_to(stdlib)
            if set(relative.parts) & {"site-packages", "dist-packages", "test", "tests", "idlelib", "tkinter", "ensurepip"}:
                continue
            output.write(source, str(relative))
    binary = Path(sys.executable).resolve()
    root = Path("/opt/service-python")
    copies = [(binary, root / "python3"), (archive, root / "stdlib.zip")]
    libraries = _libraries(binary)
    extensions = Path(sysconfig.get_config_var("DESTSHARED"))
    for source in extensions.glob("*.so"):
        copies.append((source, root / "dynload" / source.name))
        libraries.update(_libraries(source))
    loader = [source for source in libraries if source.name.startswith("ld-linux-")]
    assert len(loader) == 1, f"expected one glibc loader, got {loader}"
    copies.append((loader[0].resolve(), root / "loader"))
    by_name = {}
    for source in sorted(libraries):
        previous = by_name.setdefault(source.name, source.resolve())
        assert previous == source.resolve(), f"conflicting Python dependency: {source.name}"
    copies.extend((source, root / "lib" / name) for name, source in by_name.items())
    return copies


def certificates(harness):
    directory = harness.directory / "service-certificates"
    directory.mkdir(exist_ok=True)
    ca, ca_key = directory / "ca.pem", directory / "ca-key.pem"
    cert, key, csr = directory / "service.pem", directory / "service-key.pem", directory / "service.csr"
    commands = [
        ["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1", "-subj", "/CN=Service test CA", "-addext", "basicConstraints=critical,CA:TRUE", "-addext", "keyUsage=critical,keyCertSign,cRLSign", "-keyout", str(ca_key), "-out", str(ca)],
        ["req", "-new", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=app.example.test", "-keyout", str(key), "-out", str(csr)],
    ]
    extension = directory / "extensions"
    extension.write_text("subjectAltName=DNS:app.example.test,DNS:other.example.test,DNS:guest.example.test\nbasicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\n")
    commands.append(["x509", "-req", "-in", str(csr), "-CA", str(ca), "-CAkey", str(ca_key), "-CAcreateserial", "-days", "1", "-extfile", str(extension), "-out", str(cert)])
    for command in commands:
        subprocess.run(["openssl"] + command, check=True, capture_output=True, timeout=30)
    der = ssl.PEM_cert_to_DER_cert(cert.read_text())
    pubkey = subprocess.run(["openssl", "x509", "-in", str(cert), "-pubkey", "-noout"], check=True, capture_output=True, timeout=10).stdout
    spki = subprocess.run(["openssl", "pkey", "-pubin", "-outform", "DER"], input=pubkey, check=True, capture_output=True, timeout=10).stdout
    return {"ca": ca, "cert": cert, "key": key, "pin": hashlib.sha256(der).hexdigest(), "spki": hashlib.sha256(spki).hexdigest()}


def guest_files(cert, gateway, host_port, peer):
    script = ("set -eu\nunset LD_LIBRARY_PATH LD_PRELOAD\n"
              "export PYTHONHOME=/opt/service-python PYTHONDONTWRITEBYTECODE=1\n"
              "export PYTHONPATH=/opt/service-python/stdlib.zip:/opt/service-python/dynload\n"
              "exec /opt/service-python/loader --inhibit-cache --library-path /opt/service-python/lib "
              f"/opt/service-python/python3 /firemage/input/service-server.py {gateway} {host_port} {peer}\n")
    return [{"path": "run.sh", "content": script},
            {"path": "service-server.py", "content": Path(__file__).with_name("service_maps_guest.py").read_text()},
            {"path": "service-cert.pem", "content": cert["cert"].read_text()},
            {"path": "service-key.pem", "content": cert["key"].read_text()}]
