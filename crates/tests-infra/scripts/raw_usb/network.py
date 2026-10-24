"""Busy USB network checks track the owned interface across udev naming and netns moves."""
import json
import os
from pathlib import Path
import shlex
import subprocess
import uuid


def run(*command):
    result = subprocess.run(command, text=True, capture_output=True, timeout=15)
    assert result.returncode == 0, f"{shlex.join(map(str, command))}: exit {result.returncode}: {result.stderr[-4096:]}"
    return result.stdout


class Interface:
    def __init__(self, physical):
        self.physical = physical
        self.index = self.address = None
        # Complete the device's queued rename before selecting a name for an ip command.
        run("udevadm", "settle", "--timeout=10")
        self.host()

    def host(self, *, returned=False):
        self.physical.ensure_current()
        nodes = list(self.physical.device.glob("*/net/*"))
        assert len(nodes) == 1, f"owned ECM device has unexpected network interfaces: {nodes}"
        node = nodes[0]
        index = int((node / "ifindex").read_text())
        address = (node / "address").read_text().strip().lower()
        assert index > 1 and (self.address is None or address == self.address), "ECM interface identity changed"
        assert self.index is None or returned or self.index == index, "ECM interface index changed before moving"
        # Host policy may replace the gadget's suggested MAC; pin the settled interface itself.
        self.index, self.address = index, address
        return node.name

    def hidden(self, namespace):
        self.physical.ensure_current()
        rows = json.loads(run("ip", "-n", namespace, "-j", "link", "show"))
        matches = [row for row in rows if row["ifindex"] == self.index and row.get("address", "").lower() == self.address]
        assert len(matches) == 1, f"owned ECM interface missing from namespace: {rows}"
        return matches[0]["ifname"]

    def set(self, *arguments, namespace=None):
        name = self.hidden(namespace) if namespace else self.host()
        prefix = ("ip", "-n", namespace) if namespace else ("ip",)
        run(*prefix, "link", "set", "dev", name, *arguments)


def verify(fixture, guest, physical, device, denied):
    interface = Interface(physical)
    namespace = "fm-raw-" + uuid.uuid4().hex[:12]
    primary, moved, created = None, False, False
    try:
        run("ip", "netns", "add", namespace)
        created = True
        interface.set("up")
        denied(guest, device)
        interface.set("down")
        interface.set("netns", namespace)
        moved = True
        interface.hidden(namespace)
        denied(guest, device)
        fixture.report["network_up_denied"] = True
        fixture.report["network_hidden_namespace_denied"] = True
    except BaseException as error:
        primary = error
        raise
    finally:
        errors = []
        if moved:
            try:
                interface.set("netns", str(os.getpid()), namespace=namespace)
            except Exception as error:
                errors.append(f"interface return: {error}")
        if created or (Path("/run/netns") / namespace).exists():
            try:
                run("ip", "netns", "del", namespace)
            except Exception as error:
                errors.append(f"namespace removal: {error}")
        # Namespace destruction also returns a physical interface if its explicit move failed.
        try:
            run("udevadm", "settle", "--timeout=10")
            interface.host(returned=True)
            interface.set("down")
        except Exception as error:
            errors.append(f"host interface restoration: {error}")
        fixture.report["network_cleanup_errors"] = errors
        if errors:
            if primary is None:
                raise AssertionError(f"ECM cleanup failed: {errors}")
            primary.add_note(f"ECM cleanup failed: {errors}")
