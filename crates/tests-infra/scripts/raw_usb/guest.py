"""Protected host-only probe channel independent of a guest network interface."""
import json
import os
from pathlib import Path
import socket
import subprocess

import raw_permissions as permissions
import raw_services
import raw_iso

BOOT = Path("/proc/sys/kernel/random/boot_id").read_text().strip()


def line(connection):
    value = bytearray()
    while len(value) <= 65536:
        part = connection.recv(1)
        if not part:
            raise EOFError("host disconnected")
        if part == b"\n":
            return json.loads(value)
        value.extend(part)
    raise AssertionError("oversized raw USB test request")


def probe(request):
    operation = request["op"]
    if operation == "diagnostics":
        result = {}
        for name, read in (("devices", permissions.devices),
                           ("vhci", lambda: Path("/sys/devices/platform/vhci_hcd.0/status").read_text()[:8192]),
                           ("partitions", lambda: Path("/proc/partitions").read_text()[-4096:]),
                           ("kernel", lambda: subprocess.run(["/bin/busybox", "dmesg"], capture_output=True,
                                text=True, check=True, timeout=3).stdout[-16384:])):
            try:
                result[name] = read()
            except Exception as error:
                result[name + "_error"] = str(error)[:1024]
        return result
    if operation == "service":
        return raw_services.probe(request["action"])
    if operation == "iso-status":
        return {"present": raw_iso.is_present()}
    if operation == "status":
        pid = int(Path("/run/raw-mdev.pid").read_text())
        os.kill(pid, 0)
        assert b"mdev" in Path(f"/proc/{pid}/cmdline").read_bytes(), "image device manager exited"
        return {"boot": BOOT, "devices": permissions.devices(), "network": sorted(p.name for p in Path("/sys/class/net").iterdir()),
                "vhci": Path("/sys/devices/platform/vhci_hcd.0/status").read_text(), "mdev": True}
    if operation in ("access", "protected", "class", "iso-access", "iso-exchange"):
        return permissions.once(request, request.get("uid", 2000))
    if operation == "hid-open":
        permissions.start(request["name"])
        return permissions.call(request["name"], {"op": "hid-open", "serial": request["serial"]})
    if operation == "hid-exchange":
        return permissions.call(request["name"], {"op": "hid-exchange", "payload": request["payload"]})
    if operation == "stream-open":
        permissions.start(request["name"])
        return permissions.call(request["name"], {"op": "open", "serial": request["serial"]})
    if operation == "stream-exchange":
        return permissions.call(request["name"], {"op": "exchange"})
    if operation == "stream-close":
        permissions.close(request["name"])
        return {"closed": True}
    if operation == "finish":
        Path("/firemage/output/result").write_text("raw-usb-direct-ok\n")
        return {"finished": True}
    raise AssertionError("unknown raw USB probe")


def main():
    assert os.geteuid() == 0
    with socket.socket(socket.AF_VSOCK, socket.SOCK_STREAM) as server:
        server.bind((socket.VMADDR_CID_ANY, 53))
        server.listen(2)
        print("FIREMAGE_RAW_USB_READY", flush=True)
        while not Path("/firemage/output/result").exists():
            channel, peer = server.accept()
            with channel:
                channel.settimeout(20)
                try:
                    assert peer[0] == 2, "raw USB probe requires host CID"
                    result = probe(line(channel))
                except Exception as error:
                    result = {"error": f"{type(error).__name__}: {error}"}
                channel.sendall(json.dumps(result).encode() + b"\n")


if __name__ == "__main__":
    main()
