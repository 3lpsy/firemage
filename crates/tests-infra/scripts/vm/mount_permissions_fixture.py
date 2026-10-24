"""Copy trusted Git binaries into the existing private Python-capable fixture."""
from pathlib import Path
import re
import shutil
import subprocess

from .service_maps_fixture import _libraries, guest_disk
from .fixture import ensure_directories


def ensure_git_runtime():
    binary = Path(shutil.which("git") or "/usr/bin/git").resolve()
    instruction = "Git is required for mount ownership acceptance; install git-core or regenerate the warm image"
    assert binary.is_file(), instruction
    result = subprocess.run([str(binary), "--version"], capture_output=True, text=True, timeout=10)
    assert result.returncode == 0 and result.stdout.startswith("git version "), instruction
    libraries = _libraries(binary)
    loaders = [source for source in libraries if source.name.startswith("ld-linux-")]
    assert len(loaders) == 1 and all(source.is_file() for source in libraries), (
        "Git acceptance requires its complete dynamic libraries and one Linux loader", libraries)
    return binary, libraries, loaders[0]


def prepare(harness):
    destination = harness.directory / "mount-permissions-rootfs.ext4"
    shutil.copyfile(guest_disk(harness), destination)
    binary, libraries, loader = ensure_git_runtime()
    root = Path("/opt/mount-git")
    copies = [(binary, root / "git"), (loader.resolve(), root / "loader")]
    copies.extend((source.resolve(), root / "lib" / source.name) for source in sorted(libraries))
    directories = {parent for _, target in copies for parent in target.parents if parent != Path("/")}
    ensure_directories(destination, directories)
    commands = ["mkdir /permissions", "mkdir /permissions/existing",
                 "set_inode_field /permissions uid 0", "set_inode_field /permissions gid 0",
                 "set_inode_field /permissions mode 040755",
                 "set_inode_field /permissions/existing uid 0", "set_inode_field /permissions/existing gid 0",
                 "set_inode_field /permissions/existing mode 040700"]
    for source, target in copies:
        assert not any(character in str(source) for character in '\n\r" '), "unsafe fixture source path"
        commands += [f"rm {target}", f"write {source} {target}", f"set_inode_field {target} mode 0100755"]
    batch = destination.with_suffix(".debugfs")
    batch.write_text("\n".join(commands) + "\n")
    subprocess.run(["debugfs", "-w", "-f", str(batch), str(destination)],
                   check=True, capture_output=True, timeout=60)
    for source, target in copies:
        result = subprocess.run(["debugfs", "-R", f"stat {target}", str(destination)],
                                check=True, capture_output=True, text=True, timeout=10)
        size = re.search(r"\bSize:\s+(\d+)", result.stdout)
        assert ("Type: regular" in result.stdout and re.search(r"Mode:\s+0755\b", result.stdout)
                and size and int(size[1]) == source.stat().st_size), (
            f"incomplete Git fixture {target}: {result.stdout} {result.stderr}")
    return destination
