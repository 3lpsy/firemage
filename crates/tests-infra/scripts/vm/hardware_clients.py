"""Verify and unpack client binaries embedded in this exact acceptance runner."""
import hashlib
import json
from pathlib import Path, PurePosixPath
import tarfile


def unpack(directory):
    bundle = Path.cwd() / "hardware-fixtures.tar.gz"
    assert bundle.is_file(), "Hardware acceptance needs a runner built with its pinned client bundle"
    destination = directory / "hardware-clients"
    destination.mkdir(mode=0o755)
    with tarfile.open(bundle, "r:gz") as archive:
        entries = archive.getmembers()
        assert len(entries) <= 64 and sum(entry.size for entry in entries) <= 256 * 1024 * 1024
        names = set()
        for entry in entries:
            path = PurePosixPath(entry.name)
            assert entry.isfile() and not path.is_absolute() and ".." not in path.parts
            assert entry.name not in names and len(path.parts) <= 2
            names.add(entry.name)
        manifest = json.load(archive.extractfile("manifest.json"))
        assert manifest["version"] == 1 and names == set(manifest["files"]) | {"manifest.json"}
        assert manifest["go_ios"]["source_sha256"] == "669fd80ac8908792c0c5715680391f0f77149af7afa7ebc8361fd2d54ce50478"
        assert manifest["go_ios"]["patch_sha256"] == "748350c289b9eecfa139a2ebfe51083eae529a04030b2a74b425483d66d765f4"
        assert manifest["ble"]["btleplug"] == "0.11.8" and manifest["ble"]["bluez_async"] == "0.8.2"
        for name, identity in manifest["files"].items():
            payload = archive.extractfile(name).read()
            assert len(payload) == identity["bytes"] and hashlib.sha256(payload).hexdigest() == identity["sha256"]
            path = destination / name
            path.parent.mkdir(mode=0o755, exist_ok=True)
            path.write_bytes(payload)
            path.chmod(0o755)
    (destination / "manifest.json").write_text(json.dumps(manifest, sort_keys=True, indent=2))
    return destination, manifest


def command(directory, binary):
    return [str(directory / binary)]
