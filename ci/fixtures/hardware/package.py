#!/usr/bin/env python3
"""Package pinned static client bytes into the acceptance runner."""
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    root = Path(__file__).resolve().parents[3]
    clients, target, output = map(Path, sys.argv[1:])
    files = {"ios": clients / "ios", "firemage-test-bluez": target / "firemage-test-bluez",
             "firemage-test-ble": target / "firemage-test-ble",
             "firemage-test-usbip": target / "firemage-test-usbip",
             "firemage-guest": Path(os.environ["FIREMAGE_GUEST_BIN_PATH"])}
    for binary in files.values():
        subprocess.run([sys.executable, str(root / "ci/build/validate-guest.py"), str(binary)],
                       check=True, capture_output=True, timeout=10)
    patch = root / "ci/fixtures/hardware/go-ios-nullable-xctest.patch"
    patch_sha = digest(patch)
    assert patch_sha == "748350c289b9eecfa139a2ebfe51083eae529a04030b2a74b425483d66d765f4"
    manifest = {"version": 1, "go_ios": {"version": "1.3.2",
        "source_sha256": "669fd80ac8908792c0c5715680391f0f77149af7afa7ebc8361fd2d54ce50478",
        "patch_sha256": patch_sha, "compiler": (clients / "go-version.txt").read_text().strip()},
        "ble": {"btleplug": "0.11.8", "bluez_async": "0.8.2", "lock_sha256": digest(root / "Cargo.lock")},
        "files": {name: {"sha256": digest(path), "bytes": path.stat().st_size}
                                    for name, path in sorted(files.items())}}
    output.parent.mkdir(parents=True, exist_ok=True)
    with output.open("wb") as raw, gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as compressed:
        with tarfile.open(mode="w", fileobj=compressed) as archive:
            payloads = [(name, path.read_bytes()) for name, path in sorted(files.items())]
            payloads.append(("manifest.json", json.dumps(manifest, sort_keys=True, indent=2).encode()))
            for name, content in payloads:
                entry = tarfile.TarInfo(name)
                entry.size, entry.mode = len(content), 0o755 if name != "manifest.json" else 0o644
                archive.addfile(entry, io.BytesIO(content))
    print(f"Hardware fixture bundle SHA-256: {digest(output)}")


if __name__ == "__main__":
    main()
