"""Run guest authorization probes under an actual unprivileged identity."""
import gzip
import json
import os
import select
import signal
import socket
import struct
import subprocess


def _denied_file(path, flags):
    try:
        descriptor = os.open(path, flags)
    except PermissionError:
        return
    os.close(descriptor)
    raise AssertionError("non-root process opened protected guest state")


def _probe():
    os.setgroups([])
    os.setgid(65534)
    os.setuid(65534)
    assert os.geteuid() == 65534 and os.getegid() == 65534 and not os.getgroups()
    with gzip.open("/proc/config.gz", "rt") as config:
        assert "CONFIG_VSOCKETS_LOOPBACK=y" in config.read().splitlines(), "hardware kernel lacks required local vsock transport"
    config = "/firemage/input/guest-control.json"
    _denied_file(config, os.O_RDONLY)
    _denied_file("/run/firemage-control/ready", os.O_RDONLY)
    _denied_file("/sys/devices/platform/vhci_hcd.0/attach", os.O_WRONLY)
    with socket.socket(socket.AF_VSOCK, socket.SOCK_STREAM) as listener:
        try:
            listener.bind((socket.VMADDR_CID_ANY, 1019))
        except PermissionError:
            pass
        else:
            raise AssertionError("non-root process bound a privileged guest service port")
    helper = subprocess.run(["/firemage/input/firemage-guest", "--control", config],
                            capture_output=True, text=True, timeout=2)
    assert helper.returncode != 0 and "require root" in helper.stderr, "non-root helper startup was accepted"
    # Prove guest-local transport works before attributing a closed privileged connection to authorization.
    with socket.socket(socket.AF_VSOCK, socket.SOCK_STREAM) as server:
        server.settimeout(2)
        server.bind((socket.VMADDR_CID_ANY, socket.VMADDR_PORT_ANY))
        server.listen(1)
        with socket.socket(socket.AF_VSOCK, socket.SOCK_STREAM) as client:
            client.settimeout(2)
            client.connect((socket.VMADDR_CID_LOCAL, server.getsockname()[1]))
            with server.accept()[0] as peer:
                peer.settimeout(2)
                client.sendall(b"local")
                assert peer.recv(5, socket.MSG_WAITALL) == b"local", "guest-local vsock transport failed"
    with socket.socket(socket.AF_VSOCK, socket.SOCK_STREAM) as connection:
        connection.settimeout(2)
        try:
            connection.connect((socket.VMADDR_CID_LOCAL, 1023))
        except ConnectionResetError:
            pass
        else:
            payload = json.dumps({"version": 1, "request_id": "nonroot", "expected_generation": 0,
                                  "generation": 0, "command": {"command": "status"}}).encode()
            try:
                connection.sendall(struct.pack(">I", len(payload)) + payload)
                assert connection.recv(1) == b"", "guest-origin control request was accepted"
            except (BrokenPipeError, ConnectionResetError):
                pass
    return {"uid": os.geteuid(), "protected_config": True, "protected_control_state": True,
            "protected_vhci": True, "privileged_port": True, "helper_requires_root": True,
            "local_transport": True, "local_control": "rejected"}


def verify():
    read, write = os.pipe()
    child = os.fork()
    if child == 0:
        os.close(read)
        try:
            result = _probe()
        except BaseException as error:
            result = {"error": f"{type(error).__name__}: {error}"}
        os.write(write, json.dumps(result).encode())
        os._exit(0)
    os.close(write)
    try:
        readable, _, _ = select.select([read], [], [], 10)
        assert readable, "unprivileged guest checks timed out"
        result = json.loads(os.read(read, 4096))
        assert "error" not in result, result
        assert result["uid"] == 65534, result
        return result
    finally:
        os.close(read)
        # Own this unreaped child until cleanup, so its numeric PID cannot be reused.
        try:
            os.kill(child, signal.SIGKILL)
        except ProcessLookupError:
            pass
        os.waitpid(child, 0)
