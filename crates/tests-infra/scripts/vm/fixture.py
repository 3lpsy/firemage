"""Refresh a private guest fixture without mounting its filesystem on the host."""
from pathlib import Path
import json
import platform
import re
import shutil
import subprocess


RUNTIME_DIRECTORIES = ("/", "/run", "/bin", "/sbin", "/lib", "/usr", "/usr/bin",
                       "/usr/sbin", "/usr/lib", "/opt", "/etc", "/var", "/tmp", "/var/tmp")


def inode_metadata(destination, paths):
    records = {}
    for path in paths:
        assert re.fullmatch(r"/[A-Za-z0-9_./+-]*", str(path)) and ".." not in Path(path).parts, f"unsafe fixture path: {path}"
        result = subprocess.run(["debugfs", "-R", f"stat {path}", str(destination)],
                                check=True, capture_output=True, text=True, timeout=10)
        record = re.search(r"Inode:\s+(\d+)\s+Type:\s+(\w+)\s+Mode:\s+([0-7]+)", result.stdout)
        owner = re.search(r"User:\s+(\d+)\s+Group:\s+(\d+)\b", result.stdout)
        if record is None or owner is None:
            assert "File not found" in result.stderr, f"unreadable fixture inode {path}: {result.stdout} {result.stderr}"
            records[str(path)] = None
            continue
        value = {"inode": int(record[1]), "type": record[2], "mode": int(record[3], 8),
                 "uid": int(owner[1]), "gid": int(owner[2])}
        size = re.search(r"\bSize:\s+(\d+)", result.stdout)
        links = re.search(r"\bLinks:\s+(\d+)", result.stdout)
        assert size and links, f"fixture inode lacks size or link count: {path}"
        value["size"] = int(size[1])
        value["links"] = int(links[1])
        link = re.search(r'Fast link dest:\s+"([^"\n]+)"', result.stdout)
        if link:
            value["link"] = link[1]
        records[str(path)] = value
    return records


def write_commands(destination, commands):
    batch = destination.with_suffix(".debugfs")
    batch.write_text("\n".join(commands) + "\n")
    subprocess.run(["debugfs", "-w", "-f", str(batch), str(destination)],
                   check=True, capture_output=True, timeout=60)


def ensure_directories(destination, directories):
    paths = sorted({Path("/"), *directories}, key=lambda path: (len(path.parts), str(path)))
    before = inode_metadata(destination, paths)
    commands = []
    for path in paths:
        record = before[str(path)]
        assert record is None or record["type"] == "directory", f"unsafe fixture directory {path}: {record}"
        if record is None:
            commands.append(f"mkdir {path}")
        commands += [f"set_inode_field {path} uid 0", f"set_inode_field {path} gid 0",
                     f"set_inode_field {path} mode 040755"]
    write_commands(destination, commands)
    after = inode_metadata(destination, paths)
    for path, record in after.items():
        assert record and (record["type"], record["mode"], record["uid"], record["gid"]) == (
            "directory", 0o755, 0, 0), f"unsafe fixture directory after repair {path}: {record}"


def ensure_runtime_permissions(destination):
    machine = platform.machine()
    assert machine in ("x86_64", "aarch64"), f"unsupported fixture architecture: {machine}"
    loader = f"ld-musl-{machine}.so.1"
    files = {"/bin/busybox": 0o755, f"/lib/{loader}": 0o755,
             "/etc/passwd": 0o644, "/etc/group": 0o644}
    links = {"/bin/sh": "/bin/busybox", f"/lib/libc.musl-{machine}.so.1": loader}
    paths = (*RUNTIME_DIRECTORIES, *files, *links)
    before = inode_metadata(destination, paths)
    for path in RUNTIME_DIRECTORIES:
        assert before[path] and before[path]["type"] == "directory", f"unsafe public fixture directory {path}: {before[path]}"
    for path in files:
        assert (before[path] and before[path]["type"] == "regular" and before[path]["size"] > 0
                and before[path]["links"] == 1), (
            f"missing or unsafe public fixture file {path}: {before[path]}")
    for path, target in links.items():
        assert before[path] and before[path]["type"] == "symlink" and before[path].get("link") == target, (
            f"unexpected public fixture link {path}: {before[path]}")
    # Repair only the private clone's public runtime; cached and private payload inodes stay intact.
    commands = []
    modes = {path: 0o1777 if path in ("/tmp", "/var/tmp") else 0o755 for path in RUNTIME_DIRECTORIES}
    for path, mode in {**modes, **files}.items():
        kind = 0o40000 if path in modes else 0o100000
        commands += [f"set_inode_field {path} uid 0", f"set_inode_field {path} gid 0",
                     f"set_inode_field {path} mode 0{kind | mode:o}"]
    write_commands(destination, commands)
    after = inode_metadata(destination, paths)
    for path, mode in {**modes, **files}.items():
        old, record = before[path], after[path]
        assert record and (record["inode"], record["type"], record["size"], record["mode"],
                           record["uid"], record["gid"]) == (
            old["inode"], old["type"], old["size"], mode, 0, 0), (
                f"public fixture repair failed {path}: before={old}, after={record}")
    for path in links:
        assert before[path] == after[path], f"public fixture link changed: {path}"
    return {"before": before, "after": after}


def prepare(source, destination, guest_helper):
    guest_helper = Path(guest_helper).resolve()
    assert guest_helper.is_file() and guest_helper.stat().st_size > 0, f"missing candidate guest helper: {guest_helper}"
    shutil.copyfile(source, destination)
    with destination.open("r+b") as disk:
        disk.truncate(128 * 1024 * 1024)
    check = subprocess.run(["e2fsck", "-f", "-y", str(destination)], capture_output=True, timeout=60)
    assert check.returncode in (0, 1), "fixture filesystem check failed"
    subprocess.run(["resize2fs", str(destination)], check=True, capture_output=True, timeout=60)
    runtime = ensure_runtime_permissions(destination)
    copies = [(Path(__file__).with_name("init.sh"), Path("/init")),
              (guest_helper, Path("/usr/local/bin/firemage-guest"))]
    paths = set()
    for name in ("curl", "openssl"):
        binary = Path(shutil.which(name) or f"/usr/bin/{name}").resolve()
        assert binary.is_file(), f"{name} is required for TLS interception acceptance"
        output = subprocess.run(["ldd", str(binary)], check=True, text=True, capture_output=True, timeout=10).stdout
        assert "not found" not in output, f"incomplete {name} fixture libraries: {output}"
        paths.update(Path(match) for match in re.findall(r"(/[^\s()]+)", output))
        copies.append((binary, Path(f"/usr/bin/{name}")))
    copies.extend((path.resolve(), path) for path in sorted(paths))
    directories = {Path("/run")}
    for _, target in copies:
        directories.update(parent for parent in target.parents if parent != Path("/"))
    ensure_directories(destination, directories)
    commands = []
    for source_path, target in copies:
        assert not any(ch in str(source_path) for ch in '\n\r" '), "unsafe fixture source path"
        commands.extend([f"rm {target}", f"write {source_path} {target}",
                         f"set_inode_field {target} uid 0", f"set_inode_field {target} gid 0",
                         f"set_inode_field {target} mode 0100755"])
    write_commands(destination, commands)
    metadata = inode_metadata(destination, [target for _, target in copies])
    for source_path, target in copies:
        record = metadata[str(target)]
        assert record and (record["type"], record["mode"], record["size"], record["uid"], record["gid"]) == (
            "regular", 0o755, source_path.stat().st_size, 0, 0), f"incomplete fixture dependency {target}: {record}"
    print("public guest fixture runtime " + json.dumps(runtime, sort_keys=True), flush=True)
