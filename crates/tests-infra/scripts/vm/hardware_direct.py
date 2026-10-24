"""Persisted direct Hardware settings and a foreground guest using the pinned client."""
import contextlib
import json
from pathlib import Path
import subprocess
import tomllib

from .hardware_fixture import Fixture, ADAPTERS, ADDRESSES
from .hardware_usbmux import UDIDS
from .logs import preserve as preserve_logs
from .service_maps_model import toml


def verify(harness):
    with Fixture(harness) as fixture:
        data = harness.directory / "direct-hardware"
        group = harness.cgroup_parent + "-hardware-direct"
        environment = dict(harness.env)
        prefix = [str(harness.binary), "direct", "-d", str(data)]

        def run(*arguments, check=True):
            result = subprocess.run(prefix + list(map(str, arguments)), env=environment,
                                    capture_output=True, text=True, timeout=180)
            if check:
                assert result.returncode == 0, f"direct Hardware command failed: {arguments}: {result.stderr[-4096:]}"
            return result

        def value(*arguments):
            return json.loads(run(*arguments).stdout)

        try:
            run("--jailer-uid-base", harness.uid_base, "--jailer-uid-count", harness.uid_count,
                "--jailer-cgroup-parent", group, "--local-asset-roots", harness.directory, "init")
            environment.pop("FIREMAGE_HARDWARE")
            persisted = tomllib.loads((data / "firemage.toml").read_text())["server"]["hardware"]
            assert persisted["usbmuxd"]["socket"] == str(fixture.usb.path)
            phone = value("hardware", "enroll", UDIDS[0], "--alias", "direct-phone")
            scan = harness.request("POST", "/v1/hardware/discovery", {})
            try:
                fixture.enroll(lambda identity: identity.get("address") == ADDRESSES[0], "direct-scan-seed")
            finally:
                harness.request("DELETE", f"/v1/hardware/discovery/{scan['id']}")
            sensor = value("hardware", "enroll", ADAPTERS[0] + "/" + ADDRESSES[0], "--alias", "direct-sensor")
            rejected = run("hardware", "enroll", ADAPTERS[1] + "/" + ADDRESSES[1], "--alias", "temporary", check=False)
            assert rejected.returncode != 0, "temporary observation survived a direct invocation boundary"
            run("kernel", "upload", harness.kernel_dir / "kernel", "--alias", "direct-linux")
            network = harness.directory / "direct-hardware-network.toml"
            network.write_text(toml({"name": "direct-hardware", "subnet": "198.19.113.0/24",
                "gateway": "198.19.113.1", "subnet6": "fd79:113::/64", "gateway6": "fd79:113::1",
                "policy": {"mode": "isolated"}}))
            run("network", "create", "--file", network)
            # Grants made before start reach the guest through the seeded environment.sh.
            script = ("set -eu\n"
                      "printf 'Hardware direct step: ios-list\\n' >&2\n"
                      "/opt/hardware/ios list > /firemage/output/ios-list\n"
                      "cat /firemage/output/ios-list\n")
            script += f"grep -q {UDIDS[0]} /firemage/output/ios-list\n"
            script += ("printf 'Hardware direct step: ble-scan\\n' >&2\n"
                       f"/opt/hardware/firemage-test-ble scan --expect {ADDRESSES[0]} > /firemage/output/ble-scan\n"
                       "cat /firemage/output/ble-scan\n"
                       "printf 'Hardware direct step: usb-stream\\n' >&2\n"
                       "export PYTHONHOME=/opt/service-python\n"
                       "export PYTHONPATH=/firemage/input:/opt/service-python/stdlib.zip:/opt/service-python/dynload\n"
                       "/opt/service-python/loader --inhibit-cache --library-path /opt/service-python/lib "
                       "/opt/service-python/python3 /firemage/input/hardware-direct-probe.py\n"
                       "printf 'direct-hardware-ok\\n' > /firemage/output/result\n")
            probe = ("import os\nfrom urllib.parse import urlsplit\nimport hardware_guest as guest\n"
                     "guest.SETTINGS['usbmuxd'] = urlsplit(os.environ['USBMUXD_SOCKET_ADDRESS']).port\n"
                     "rows = guest.probe({'kind':'usb','message':{'MessageType':'ListDevices'}})['DeviceList']\n"
                     "assert len(rows) == 1\n"
                     "assert guest.probe({'kind':'stream-open','name':'direct','device':rows[0]['DeviceID']})['ok']\n"
                     "assert guest.probe({'kind':'stream-exchange','name':'direct'})['bytes'] == 16384\n"
                     "guest.probe({'kind':'stream-close','name':'direct'})\n")
            spec = {"name": "direct-hardware", "kind": "job", "memory_mib": 384,
                "security": {"mode": "jailed"},
                "boot_args": "console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw init=/init",
                "rootfs": {"kind": "local", "path": str(fixture.disk)},
                "network": {"network": "direct-hardware", "address": "198.19.113.2", "address6": "fd79:113::2", "mac": "02:00:00:00:11:32"},
                "files": [{"path": "run.sh", "content": script},
                          {"path": "hardware-direct-probe.py", "content": probe},
                          {"path": "hardware_guest.py", "content": Path(__file__).with_name('hardware_guest.py').read_text()}]}
            document = harness.directory / "direct-hardware-vm.toml"
            document.write_text('version=1\nkernel_alias="direct-linux"\n[vm]\n' + toml(spec))
            vm = value("vm", "import", "--file", document)["id"]
            value("hardware", "grant", phone["id"], "--vm", vm, "--access", "ios-device")
            status = value("hardware", "grant", sensor["id"], "--vm", vm, "--access", "observe")
            original = status["endpoints"]
            settings = run("vm", "hardware", "env", vm).stdout
            assert "gateway.firemage.internal" in settings and "USBMUXD_SOCKET_ADDRESS" in settings
            run("vm", "start", vm)
            output = harness.directory / "direct-hardware-result"
            run("vm", "file", "cp", vm, "firemage/output/result", output)
            assert output.read_text() == "direct-hardware-ok\n"
            assert value("hardware", "status", "--vm", vm)["endpoints"] == original
            run("hardware", "revoke", phone["id"], "--vm", vm)
            run("hardware", "revoke", sensor["id"], "--vm", vm)
            run("vm", "delete", vm)
            run("dispose", "--yes")
            assert not data.exists(), "direct disposal retained hardware state"
        finally:
            if data.exists():
                preserve_logs(data, harness.results, direct=True)
                with contextlib.suppress(Exception):
                    run("dispose", "--yes")
    print("PASS direct Hardware: persisted backend settings, durable grants and real guest clients", flush=True)
