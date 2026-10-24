"""Versioned, streaming corpus generation. No production manifest code is used."""
import hashlib
import os
from pathlib import Path
import socket
import struct

GENERATOR = "shake256-block-v1"
SEED = b"firemage-sync-benchmark-2026-10-06-v1"
BLOCK = 64 * 1024
STAMP_NS = 1_730_000_000_123_456_789


def block(index, number, seed=SEED):
    return hashlib.shake_256(seed + struct.pack(">QQ", index, number)).digest(BLOCK)


def write_file(path, size, index, *, duplicate=False):
    path = os.path.abspath(os.fsencode(path))
    parent = os.path.dirname(path)
    created = []
    while not os.path.exists(parent):
        created.append(parent)
        parent = os.path.dirname(parent)
    os.makedirs(os.path.dirname(path), mode=0o755, exist_ok=True)
    for directory in reversed(created):
        os.chmod(directory, 0o755)
    hasher = hashlib.sha256()
    with open(path, "wb") as target:
        for number, offset in enumerate(range(0, size, BLOCK)):
            data = block(0 if duplicate else index, number)[:min(BLOCK, size - offset)]
            target.write(data)
            hasher.update(data)
    os.chmod(path, 0o644)
    os.utime(path, ns=(STAMP_NS, STAMP_NS))
    return hasher.hexdigest()


def tree(root, count, size, *, sdk=False, whole_seconds=False, duplicate=False):
    root = Path(root)
    root.mkdir(parents=True, exist_ok=True)
    for index in range(count):
        name = f"pkg-{index // 100:04}/generated/type-{index:06}.rs" if sdk else f"d{index // 256:04}/f{index:06}"
        write_file(root / name, size, index, duplicate=duplicate)
    stamp = STAMP_NS // 1_000_000_000 * 1_000_000_000 if whole_seconds else STAMP_NS
    for directory, directories, files in os.walk(root, topdown=False):
        for name in files:
            os.utime(Path(directory) / name, ns=(stamp, stamp))
        os.utime(directory, ns=(stamp, stamp))


def special(root, kind, maximum=16 * 1024 * 1024):
    root = Path(root)
    tree(root, 8, 1024)
    held = []
    if kind == "sparse":
        with (root / "sparse").open("wb") as output:
            output.write(block(100, 0))
            output.seek(maximum - BLOCK)
            output.write(block(100, 1))
        (root / "sparse").chmod(0o644)
    elif kind == "hardlinks":
        write_file(root / "inode", maximum - 1, 101)
        for index in range(8):
            os.link(root / "inode", root / f"link-{index}")
    elif kind == "names":
        long = root.joinpath(*["segment-" + "x" * 112 for _ in range(7)])
        write_file(long / ("n" * 250), 4096, 102)
        write_file(os.fsencode(root) + b"/invalid-\xff", 123, 103)
    elif kind == "symlinks":
        os.symlink("d0000/f000000", root / "relative-link")
        os.symlink("d0000", root / "directory-link")
        os.symlink("absent", root / "dangling-link")
    elif kind == "sockets":
        for index in range(160):
            sock = socket.socket(socket.AF_UNIX)
            sock.bind(str(root / f"socket-{index:03}"))
            held.append(sock)
    elif kind == "oversized":
        for index in range(160):
            with (root / f"oversized-{index:03}").open("wb") as output:
                output.truncate(maximum + 1)
            (root / f"oversized-{index:03}").chmod(0o644)
    elif kind == "near-file-limit":
        write_file(root / "near-limit", maximum - 1, 104)
    elif kind == "protection":
        for index, name in enumerate(("retained-size", "retained-link", "external-hardlink")):
            write_file(root / name, 64, 400 + index)
    else:
        raise ValueError(f"unknown special corpus: {kind}")
    return held


def mutate(root, operation, ordinal=0):
    root = Path(root)
    path = root / f"d{ordinal // 256:04}/f{ordinal:06}"
    if operation == "edit":
        write_file(path, 4096, 100000 + ordinal)
    elif operation == "mode":
        path.chmod(0o755)
    elif operation == "xattr":
        os.setxattr(path, "user.firemage-bench", str(ordinal).encode())
    elif operation == "rename":
        path.rename(root / f"renamed-{ordinal}")
    elif operation == "subtree":
        (root / f"d{ordinal:04}").rename(root / f"moved-{ordinal}")
    elif operation == "delete":
        path.unlink()
    else:
        raise ValueError(operation)
