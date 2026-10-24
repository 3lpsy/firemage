"""Independent filesystem oracle, including raw names, links, modes and user xattrs."""
import base64
import hashlib
import json
import os
import stat
import threading
import time

from contract import cleanup_phase, ensure_running


def encode(value):
    return base64.b64encode(value).decode("ascii")


def snapshot(root, *, ignored=(), max_file_bytes=None, file_timestamps=False):
    root = os.fsencode(root)
    records, inodes = {}, {}
    pending = [b""]
    while pending:
        relative = pending.pop()
        with os.scandir(os.path.join(root, relative)) as entries:
            for entry in sorted(entries, key=lambda item: item.name):
                name = os.path.join(relative, entry.name)
                if any(name == prefix or name.startswith(prefix + b"/") for prefix in ignored):
                    continue
                info = entry.stat(follow_symlinks=False)
                record = {"mode": stat.S_IMODE(info.st_mode), "xattrs": {}}
                if stat.S_ISREG(info.st_mode):
                    if max_file_bytes is not None and info.st_size > max_file_bytes:
                        continue
                    with open(entry.path, "rb") as file:
                        sha = hashlib.file_digest(file, "sha256").hexdigest()
                    record.update(kind="file", size=info.st_size, sha256=sha)
                    if file_timestamps:
                        record["modified_ns"] = info.st_mtime_ns
                    inodes.setdefault((info.st_dev, info.st_ino), []).append(name)
                elif stat.S_ISDIR(info.st_mode):
                    record["kind"] = "directory"
                    pending.append(name)
                elif stat.S_ISLNK(info.st_mode):
                    record.update(kind="symlink", target=encode(os.readlink(entry.path)))
                else:
                    continue
                if record["kind"] != "symlink":
                    for attr in os.listxattr(entry.path, follow_symlinks=False):
                        if attr == "user.firemage-bench":
                            record["xattrs"][attr] = encode(os.getxattr(entry.path, attr, follow_symlinks=False))
                records[encode(name)] = record
    for paths in inodes.values():
        if len(paths) > 1:
            group = encode(min(paths))
            for path in paths:
                records[encode(path)]["hardlink_group"] = group
    return dict(sorted(records.items()))


def mismatch(expected, actual):
    absent = expected.keys() - actual.keys()
    extra = actual.keys() - expected.keys()
    changed = sorted(name for name in expected.keys() & actual.keys() if expected[name] != actual[name])
    def short(value, maximum=128):
        return value if len(value) <= maximum else value[:maximum] + "..."
    def metadata(field, value):
        if field == "mode" and isinstance(value, int):
            return f"{value:04o}"
        if value is None or isinstance(value, (int, bool)):
            return value
        return short(value if isinstance(value, str) else json.dumps(value, sort_keys=True), 256)
    result = {"missing": [short(name) for name in sorted(absent)[:5]],
              "extra": [short(name) for name in sorted(extra)[:5]],
              "changed": [short(name) for name in changed[:5]],
              "counts": {"missing": len(absent), "extra": len(extra), "changed": len(changed)},
              "differences": []}
    for name in changed[:3]:
        for field in sorted(expected[name].keys() | actual[name].keys()):
            before, after = expected[name].get(field), actual[name].get(field)
            if before == after:
                continue
            difference = {"path": short(name), "field": field,
                          "expected": metadata(field, before), "actual": metadata(field, after)}
            result["differences"].append(difference)
            if len(json.dumps(result)) > 3500:
                result["differences"].pop()
                result["details_truncated"] = True
                return result
    return result


def verify(root, expected, **options):
    actual = snapshot(root, **options)
    if expected != actual:
        raise AssertionError(f"independent filesystem oracle: {mismatch(expected, actual)}")


def storage_bytes(root):
    logical, allocated, inodes = 0, 0, set()
    for directory, _, files in os.walk(root, followlinks=False):
        for name in files:
            try:
                info = os.stat(os.path.join(directory, name), follow_symlinks=False)
            except FileNotFoundError:
                continue
            identity = info.st_dev, info.st_ino
            if stat.S_ISREG(info.st_mode) and identity not in inodes:
                logical += info.st_size
                allocated += info.st_blocks * 512
                inodes.add(identity)
    return {"logical_bytes": logical, "allocated_bytes": allocated}


def first_visible(path, expected_sha, expected_size, done, observed, start, interval=0.02):
    cpu = time.thread_time_ns()
    while True:
        try:
            info = os.stat(path, follow_symlinks=False)
            if stat.S_ISREG(info.st_mode) and info.st_size == expected_size:
                visible = time.monotonic_ns()
                with open(path, "rb") as source:
                    correct = hashlib.file_digest(source, "sha256").hexdigest() == expected_sha
                    after = os.fstat(source.fileno())
                if correct and (info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns) == (
                    after.st_dev, after.st_ino, after.st_size, after.st_mtime_ns):
                    observed["first_correct_visibility_ns"] = visible - start
                    observed["visibility_oracle_cpu_ns"] = time.thread_time_ns() - cpu
                    return
        except (FileNotFoundError, IsADirectoryError):
            pass
        if done.is_set():
            observed["visibility_oracle_cpu_ns"] = time.thread_time_ns() - cpu
            return
        done.wait(interval)


class Visibility:
    def __init__(self, sentinel):
        self.sentinel = sentinel
        self.ready, self.done = threading.Event(), threading.Event()
        self.origin, self.thread, self.error = None, None, None
        self.observed = {"first_correct_visibility_ns": None}

    def start(self, origin):
        if self.origin is None:
            self.origin = origin
            self.ready.set()

    def _observe(self):
        self.ready.wait()
        if self.origin is not None:
            try:
                first_visible(*self.sentinel, self.done, self.observed, self.origin)
            except Exception as error:
                self.error = error

    def __enter__(self):
        if self.sentinel:
            self.thread = threading.Thread(target=self._observe, daemon=True)
            self.thread.start()
        return self

    def __exit__(self, _kind, error, _traceback):
        with cleanup_phase(check_case=error is None):
            self.done.set()
            self.ready.set()
            if self.thread:
                self.thread.join(timeout=10)
                if self.thread.is_alive():
                    raise RuntimeError("visibility oracle failed to stop")
            if self.error is not None:
                raise self.error
        if error is None:
            ensure_running()
