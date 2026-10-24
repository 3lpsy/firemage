"""Install the pinned object-storage fixture for standalone infrastructure tests."""
import argparse
import hashlib
import os
from pathlib import Path
import platform
import subprocess
import tempfile


SHA256 = "f98d317942bb341151a2775162016bb50cf86b865d0108de03eb5db16e2120cd"
URL = "https://garagehq.deuxfleurs.fr/_releases/v2.3.0/x86_64-unknown-linux-musl/garage"


def is_verified(path):
    path = Path(path)
    if path.is_symlink() or not path.is_file() or not os.access(path, os.X_OK):
        return False
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest() == SHA256


def install(destination):
    destination = Path(destination)
    if is_verified(destination):
        return destination
    if platform.machine() != "x86_64":
        raise RuntimeError("Garage infrastructure fixture is pinned for x86_64")
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".garage-", dir=destination.parent) as scratch:
        downloaded = Path(scratch) / "garage"
        subprocess.run([
            "curl", "--ipv4", "--fail", "--silent", "--show-error", "--location",
            "--proto", "=https", "--proto-redir", "=https", "--connect-timeout", "30",
            "--retry", "3", "--retry-all-errors", "--retry-max-time", "600",
            "--max-time", "600", URL, "--output", str(downloaded),
        ], check=True, timeout=610)
        downloaded.chmod(0o755)
        if not is_verified(downloaded):
            raise RuntimeError("Garage fixture SHA256 mismatch")
        os.replace(downloaded, destination)
    return destination


def resolve(preferred, fallback):
    if is_verified(preferred):
        return Path(preferred)
    if "FIREMAGE_TEST_GARAGE_BIN" in os.environ:
        raise RuntimeError("FIREMAGE_TEST_GARAGE_BIN must name the verified Garage 2.3.0 executable")
    return install(fallback)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--check", action="store_true")
    arguments = parser.parse_args()
    if arguments.check:
        raise SystemExit(0 if is_verified(arguments.destination) else 1)
    install(arguments.destination)
