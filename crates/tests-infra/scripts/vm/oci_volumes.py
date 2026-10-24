"""A managed OCI volume that survives a root disk rebuild, plus guest no_proxy and CA trust."""
import gzip
import io
import json
import os
import re
import shutil
import tarfile

from .cli_shell import Shell
from .harness import wait_for

NETWORK = "oci-volumes"
READY = "FIREMAGE_VOLUMES_READY"
TRUST_STUB = b"#!/bin/sh\necho call >> /root/trust-calls\n"
# A first start or a rebuild pulls and builds a root disk inside the request. The server
# finishes it even if the client gives up, so allow a loaded CI host far more than 30 s.
BUILD_TIMEOUT = 300


def verify(harness, rootfs, server, directory, manifest, config):
    from .oci import digest
    image_b, config_b, layer_b = trust_tool_image(directory, manifest, config)
    server.files.update({
        f"/v2/test/image/manifests/{digest(image_b)}": (image_b, "application/vnd.oci.image.manifest.v1+json"),
        f"/v2/test/image/blobs/{digest(config_b)}": (config_b, "application/vnd.oci.image.config.v1+json"),
        f"/v2/test/image/blobs/{digest(layer_b)}": (layer_b, "application/vnd.oci.image.layer.v1.tar+gzip"),
    })
    rootfs_b = dict(rootfs, image=rootfs["image"].split("@")[0] + "@" + digest(image_b))
    harness.request("POST", "/v1/networks", {"name": NETWORK, "subnet": "198.19.116.0/24",
                                             "gateway": "198.19.116.1", "policy": {"mode": "firemage-only"}})
    harness.networks.append(NETWORK)
    attachment = harness.request("GET", f"/v1/networks/{NETWORK}/suggestion")
    vm = harness.define("oci-volumes", f"set -eu\nprintf '{READY}\\n'\n", rootfs=rootfs, kind="persistent",
        boot_args="console=ttyS0 reboot=k panic=1 pci=off root=/dev/vda rw", web_terminal={},
        network=attachment, volumes=[{"name": "cache", "size_mib": 256, "guest_path": "/cache"}])
    disk = harness.data / "vms" / vm / "volume-cache.ext4"

    # Boot 1 on image A, which has no trust tool.
    boot(harness, vm)
    console = harness.console(vm)
    assert "[firemage] volume cache mounted at /cache" in console, console[-4000:]
    assert "[firemage] no system trust tool; HTTPS clients use SSL_CERT_FILE" in console, console[-4000:]
    output = shell(harness, vm, "set -eu\nprintf 'no_proxy=<%s>\\n' \"$no_proxy\"\n"
        "awk '$2 == \"/cache\" { print \"mount=\" $3 \",\" $4 }' /proc/mounts\n"
        "printf 'kept\\n' > /cache/keep\nprintf 'dropped\\n' > /root/drop\n"
        # vm stop kills the VMM without a guest sync.
        "sync\necho VOLUMES_BOOT_A_OK\n")
    assert "no_proxy=<localhost,127.0.0.1,::1>" in output, output
    mount = re.search(r"mount=(\S+)", output)
    options = mount[1].split(",") if mount else []
    assert options[:1] == ["ext4"] and {"nodev", "nosuid"} <= set(options), output
    assert "VOLUMES_BOOT_A_OK" in output, output
    harness.action(vm, "stop")
    harness.state(vm, "stopped")
    info = os.stat(disk)
    assert info.st_size == 256 * 1024 * 1024 and 0 < info.st_blocks * 512 < info.st_size, info
    [listed] = harness.request("GET", f"/v1/vms/{vm}/volumes")
    usage = listed["disk"] or {}
    assert usage.get("capacity_bytes") == info.st_size and 0 < usage.get("allocated_bytes", 0) < info.st_size, listed

    # Rebuild onto image B: the root disk is replaced, the volume is kept.
    rebuilt = harness.request("POST", f"/v1/vms/{vm}/actions", {"action": "rebuild", "rootfs": rootfs_b},
                              timeout=BUILD_TIMEOUT)
    assert rebuilt["state"] == "stopped" and rebuilt["spec"]["rootfs"]["image"] == rootfs_b["image"], rebuilt
    assert not (harness.data / "vms" / vm / "rootfs-next.ext4").exists()
    boot(harness, vm)
    output = shell(harness, vm, "set -eu\ncat /cache/keep\n[ ! -e /root/drop ] && echo DROP_GONE\n"
        "[ \"$(cat /usr/local/share/ca-certificates/firemage-egress.crt)\" = "
        "\"$(cat /firemage/input/firemage/ca.pem)\" ] && echo ANCHOR_MATCH\n"
        "printf 'calls=%s\\n' \"$(grep -c call /root/trust-calls)\"\necho VOLUMES_BOOT_B_OK\n")
    for expected in ("kept", "DROP_GONE", "ANCHOR_MATCH", "calls=1", "VOLUMES_BOOT_B_OK"):
        assert expected in output, (expected, output)
    harness.action(vm, "stop")
    harness.state(vm, "stopped")

    harness.request("DELETE", f"/v1/vms/{vm}/volumes/cache")
    assert not disk.exists(), "volume delete kept the disk"
    listed = harness.request("GET", f"/v1/vms/{vm}/volumes")
    assert listed[0]["disk"] is None, listed
    harness.request("DELETE", f"/v1/vms/{vm}")
    assert not (harness.data / "vms" / vm).exists(), "VM delete kept its directory"
    harness.request("DELETE", f"/v1/networks/{NETWORK}")
    print("PASS OCI volumes: labeled nodev,nosuid mount, kept across a rebuild that drops root disk "
          "changes, loopback no_proxy, CA trust step with and without a tool, volume listing and delete", flush=True)


def boot(harness, vm):
    """Starts `vm` and waits for this boot's workload; the serial log may span boots."""
    before = harness.console(vm).count(READY)
    harness.request("POST", f"/v1/vms/{vm}/actions", {"action": "start"}, timeout=BUILD_TIMEOUT)
    wait_for("volume VM workload", lambda: harness.console(vm).count(READY) > before, 120)


def shell(harness, vm, script):
    # The helper may still be starting; retry until a session answers.
    def attempt():
        code, output = Shell(harness, [vm, "--", "/bin/sh", "-c", script]).wait()
        return (code, output) if code != 255 else None
    code, output = wait_for("volume VM shell", attempt, 60)
    assert code == 0, (code, output)
    return output


def trust_tool_image(directory, manifest, config):
    """Image B: image A plus a layer with a recording `update-ca-certificates` stub."""
    from .oci import descriptor, digest
    archive = directory / "trust-layer.tar"
    with tarfile.open(archive, "w", format=tarfile.PAX_FORMAT) as layer:
        for name in ("usr", "usr/sbin", "usr/local", "usr/local/share", "usr/local/share/ca-certificates"):
            layer.addfile(entry(name, tarfile.DIRTYPE, 0))
        layer.addfile(entry("usr/sbin/update-ca-certificates", tarfile.REGTYPE, len(TRUST_STUB)),
                      io.BytesIO(TRUST_STUB))
    compressed = directory / "trust-layer.tar.gz"
    with archive.open("rb") as source, gzip.open(compressed, "wb") as target:
        shutil.copyfileobj(source, target)
    content = json.loads(config.read_text())
    content["rootfs"]["diff_ids"].append(digest(archive))
    config_b = directory / "trust-config.json"
    config_b.write_text(json.dumps(content, separators=(",", ":")))
    content = json.loads(manifest.read_text())
    content["config"] = descriptor(config_b, "application/vnd.oci.image.config.v1+json")
    content["layers"].append(descriptor(compressed, "application/vnd.oci.image.layer.v1.tar+gzip"))
    image_b = directory / "trust-manifest.json"
    image_b.write_text(json.dumps(content, separators=(",", ":")))
    return image_b, config_b, compressed


def entry(name, kind, size):
    info = tarfile.TarInfo(name)
    info.type, info.size, info.mode = kind, size, 0o755
    info.uid = info.gid = 0
    info.uname = info.gname = "root"
    return info
