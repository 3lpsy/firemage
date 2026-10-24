"""Reject real guest bind aliases before identity or permission writes."""
import ctypes
import json
import os
from pathlib import Path
import subprocess

HELPER = "/usr/local/bin/firemage-guest"
libc = ctypes.CDLL(None, use_errno=True)
libc.mount.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.c_char_p,
                       ctypes.c_ulong, ctypes.c_void_p]
libc.umount2.argtypes = [ctypes.c_char_p, ctypes.c_int]
root = Path("/tmp/mount-alias-fixture")
root.mkdir(mode=0o755, exist_ok=True)


def metadata(path):
    value = path.stat()
    try:
        identity = os.getxattr(path, "user.firemage.mount-identity")
    except OSError as error:
        assert error.errno in (61, 95), error
        identity = None
    return value.st_uid, value.st_gid, value.st_mode, identity


def rejected(sources, destinations, suffix=""):
    mounted = []
    before = [metadata(path) for path in sources]
    try:
        for source, destination in zip(sources, destinations):
            destination.mkdir(mode=0o755, parents=True, exist_ok=True)
            assert libc.mount(os.fsencode(source), os.fsencode(destination), None, 4096, None) == 0, ctypes.get_errno()
            mounted.append(destination)
        definitions = [{"attachment": {"mount_id": f"alias-{index}", "guest_path": str(destination) + suffix,
            "permissions": {"uid": 1000, "gid": 1000, "directory_mode": 511}},
            "limits": {}, "ignore": []} for index, destination in enumerate(destinations)]
        config = root / "config.json"
        config.write_text(json.dumps(definitions))
        result = subprocess.run([HELPER, "--files", str(config)], capture_output=True, text=True, timeout=10)
        assert result.returncode != 0, result.stdout + result.stderr
        assert "bind mount" in result.stderr or "aliased filesystem" in result.stderr, result.stderr
        assert [metadata(path) for path in sources] == before, "alias rejection changed a protected inode"
    finally:
        for destination in reversed(mounted):
            assert libc.umount2(os.fsencode(destination), 0) == 0, ctypes.get_errno()


private = Path("/run/firemage-control")
tree = root / "ordinary"
(tree / "child").mkdir(parents=True, exist_ok=True)
rejected([Path("/")], [root / "root-alias"])
rejected([Path("/run")], [root / "run-alias"])
rejected([private], [root / "private-alias"])
rejected([private], [root / "ancestor"], "/uncreated-child")
assert not (private / "uncreated-child").exists(), "unsupported alias ancestor was traversed"
rejected([tree, tree / "child"], [root / "disjoint-one", root / "disjoint-two"])
separate = root / "separate"
separate.mkdir(exist_ok=True)
assert libc.mount(b"tmpfs", os.fsencode(separate), b"tmpfs", 0, None) == 0, ctypes.get_errno()
try:
    rejected([separate], [root / "filesystem-alias"])
finally:
    assert libc.umount2(os.fsencode(separate), 0) == 0, ctypes.get_errno()
print("FIREMAGE_MOUNT_ALIASES_REJECTED", flush=True)
