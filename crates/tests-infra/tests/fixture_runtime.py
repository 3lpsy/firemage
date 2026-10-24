"""Check the trusted private guest image's runtime with real ext4 tooling."""
import contextlib
import hashlib
import io
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import MagicMock, patch

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from vm import fixture
from vm import mount_permissions
from vm.mount_permissions_fixture import prepare as permissions_prepare


def command(*arguments):
    return subprocess.run(arguments, check=True, capture_output=True, text=True, timeout=60)


def make_fixture(directory):
    stage = directory / "stage"
    for path in fixture.RUNTIME_DIRECTORIES:
        (stage / path.lstrip("/")).mkdir(parents=True, exist_ok=True)
    machine = platform.machine()
    for path, value in {"bin/busybox": b"trusted shell fixture\n",
                        f"lib/ld-musl-{machine}.so.1": b"trusted loader fixture\n",
                        "etc/passwd": b"root:x:0:0::/root:/bin/sh\n",
                        "etc/group": b"root:x:0:\n", "etc/shadow": b"private account data\n"}.items():
        (stage / path).write_bytes(value)
    (stage / "bin/sh").symlink_to("/bin/busybox")
    (stage / f"lib/libc.musl-{machine}.so.1").symlink_to(f"ld-musl-{machine}.so.1")
    (stage / "private").mkdir()
    (stage / "private/payload").write_bytes(b"private application payload\x00\xff")
    archive = directory / "rootfs.tar"

    def metadata(entry):
        entry.uid = entry.gid = 0
        entry.mode = (0o1777 if entry.name in ("tmp", "var/tmp") else
                      0o700 if entry.name == "private" else
                      0o600 if entry.name in ("private/payload", "etc/shadow") else
                      0o755 if entry.isdir() or entry.name.startswith(("bin/", "lib/")) else 0o644)
        return entry

    with tarfile.open(archive, "w") as output:
        for path in sorted(stage.iterdir()):
            output.add(path, arcname=path.name, filter=metadata)
    extracted = directory / "extracted"
    extracted.mkdir()
    previous = os.umask(0o077)
    try:
        command("tar", "--extract", "--file", str(archive), "--directory", str(extracted),
                "--no-same-owner", "--no-same-permissions")
    finally:
        os.umask(previous)
    disk = directory / "source.ext4"
    with disk.open("wb") as output:
        output.truncate(16 * 1024 * 1024)
    command("mkfs.ext4", "-q", "-F", "-d", str(extracted), str(disk))
    # Model a warm builder whose identity differs from either guest workload user.
    fixture.write_commands(disk, [f"set_inode_field {path} {field} 2345"
                                 for path in (*fixture.RUNTIME_DIRECTORIES, "/bin/busybox",
                                              f"/lib/ld-musl-{machine}.so.1", "/etc/passwd", "/etc/group")
                                 for field in ("uid", "gid")])
    return disk, archive


def accessible(record, uid, required):
    shift = 6 if record["uid"] == uid else 3 if record["gid"] == uid else 0
    return record["mode"] >> shift & required == required


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


class PrivateRuntime(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        missing = [name for name in ("mkfs.ext4", "debugfs", "e2fsck", "resize2fs",
                                     "tar", "curl", "openssl", "ldd", "git") if not shutil.which(name)]
        assert not missing, f"private runtime fixture tests require: {missing}"

    def test_actual_private_helpers_restore_both_users_access_without_changing_private_inodes(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source, _ = make_fixture(root)
            original_hash = digest(source)
            paths = (*fixture.RUNTIME_DIRECTORIES, "/bin/sh", "/bin/busybox",
                     f"/lib/ld-musl-{platform.machine()}.so.1",
                     f"/lib/libc.musl-{platform.machine()}.so.1", "/etc/passwd", "/etc/group",
                     "/etc/shadow", "/private", "/private/payload")
            before = fixture.inode_metadata(source, paths)
            for uid in (1000, 1001):
                self.assertFalse(accessible(before["/bin"], uid, 5))
                self.assertFalse(accessible(before["/bin/busybox"], uid, 5))
                self.assertFalse(accessible(before["/tmp"], uid, 3))
            harness = SimpleNamespace(directory=root, rootfs=root / "prepared.ext4")
            helper = root / "firemage-guest"
            helper.write_bytes(b"fixture guest helper\n")
            previous = os.umask(0o077)
            try:
                with contextlib.redirect_stdout(io.StringIO()) as receipt:
                    fixture.prepare(source, harness.rootfs, helper)
                final = permissions_prepare(harness)
            finally:
                os.umask(previous)
            self.assertIn('"before"', receipt.getvalue())
            self.assertIn('"after"', receipt.getvalue())
            after = fixture.inode_metadata(final, paths)
            preserved = ("/bin/sh", f"/lib/libc.musl-{platform.machine()}.so.1",
                         "/etc/shadow", "/private", "/private/payload")
            for path in preserved:
                self.assertEqual(after[path], before[path], path)
            for path, expected in (("/private/payload", b"private application payload\x00\xff"),
                                   ("/etc/shadow", b"private account data\n"),
                                   ("/bin/busybox", b"trusted shell fixture\n")):
                output = root / "dump"
                command("debugfs", "-R", f"dump {path} {output}", str(final))
                self.assertEqual(output.read_bytes(), expected)
                output.unlink()
            apps = fixture.inode_metadata(final, ("/opt/service-python", "/opt/service-python/lib",
                "/opt/service-python/dynload", "/opt/service-python/loader", "/opt/service-python/python3",
                "/opt/service-python/stdlib.zip", "/opt/mount-git", "/opt/mount-git/lib",
                "/opt/mount-git/loader", "/opt/mount-git/git"))
            for uid in (1000, 1001):
                for path, record in {**after, **apps}.items():
                    if path in preserved:
                        continue
                    required = 3 if path in ("/tmp", "/var/tmp") else 4 if path.startswith("/etc/") else 5
                    self.assertTrue(accessible(record, uid, required), (uid, path, record))
                    self.assertEqual((record["uid"], record["gid"]), (0, 0), path)
                for path in ("/tmp", "/var/tmp"):
                    self.assertEqual(after[path]["mode"], 0o1777)
            self.assertEqual(digest(source), original_hash)

    def test_type_and_link_preflight_refuses_before_public_metadata_changes(self):
        for defect in ("missing-loader", "binary-symlink", "directory-symlink", "wrong-shell-link"):
            with self.subTest(defect=defect), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                disk, _ = make_fixture(root)
                target = f"/lib/ld-musl-{platform.machine()}.so.1" if defect == "missing-loader" else "/bin/busybox"
                if defect == "missing-loader":
                    commands = [f"rm {target}"]
                elif defect == "binary-symlink":
                    commands = [f"rm {target}", f"symlink {target} /private/payload"]
                elif defect == "directory-symlink":
                    commands = ["set_inode_field /opt mode 0120777"]
                else:
                    commands = ["rm /bin/sh", "symlink /bin/sh /private/payload"]
                fixture.write_commands(disk, commands)
                before = fixture.inode_metadata(disk, ("/", "/run", "/tmp", "/etc/shadow"))
                with self.assertRaises(AssertionError):
                    fixture.ensure_runtime_permissions(disk)
                self.assertEqual(fixture.inode_metadata(disk, before), before)

    def test_zero_exit_debugfs_mode_failure_is_detected_before_vm_admission(self):
        with tempfile.TemporaryDirectory() as temporary:
            disk, _ = make_fixture(Path(temporary))
            original = fixture.write_commands

            def rejected_mode(destination, commands):
                original(destination, [command.replace("set_inode_field /bin mode 040755",
                    "set_inode_field /bin unknown_mode 040755") for command in commands])

            with patch.object(fixture, "write_commands", side_effect=rejected_mode):
                with self.assertRaisesRegex(AssertionError, "public fixture repair failed /bin:"):
                    fixture.ensure_runtime_permissions(disk)

    def test_copy_directory_preflight_preserves_unexpected_symlink_and_private_tree(self):
        with tempfile.TemporaryDirectory() as temporary:
            disk, _ = make_fixture(Path(temporary))
            fixture.write_commands(disk, ["symlink /opt/foreign /private"])
            paths = ("/", "/opt", "/opt/foreign", "/private", "/private/payload")
            before = fixture.inode_metadata(disk, paths)
            with self.assertRaisesRegex(AssertionError, "unsafe fixture directory"):
                fixture.ensure_directories(disk, (Path("/opt"), Path("/opt/foreign"), Path("/opt/foreign/lib")))
            self.assertEqual(fixture.inode_metadata(disk, paths), before)

    def test_public_file_hardlink_cannot_widen_a_private_alias(self):
        with tempfile.TemporaryDirectory() as temporary:
            disk, _ = make_fixture(Path(temporary))
            fixture.write_commands(disk, ["ln /etc/passwd /private/account-alias",
                                         "set_inode_field /etc/passwd links_count 2"])
            paths = ("/", "/bin", "/etc/passwd", "/private", "/private/account-alias", "/etc/shadow")
            before = fixture.inode_metadata(disk, paths)
            self.assertEqual(before["/etc/passwd"]["inode"], before["/private/account-alias"]["inode"])
            with self.assertRaisesRegex(AssertionError, "missing or unsafe public fixture file /etc/passwd"):
                fixture.ensure_runtime_permissions(disk)
            self.assertEqual(fixture.inode_metadata(disk, paths), before)

    def test_warm_creator_uses_actual_tar_permission_preservation_under_private_umask(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            _, archive = make_fixture(root)
            destination = root / "creator"
            destination.mkdir()
            (root / "rootfs.tar").write_bytes(archive.read_bytes())
            script = (ROOT / "ci/internal/runner/ci-fixtures.sh").read_text().splitlines()
            extraction = [line for line in script if line.startswith("tar --extract ")]
            self.assertEqual(len(extraction), 1)
            previous = os.umask(0o077)
            try:
                subprocess.run(["bash", "-c", extraction[0]], check=True, capture_output=True,
                               timeout=30, env={**os.environ, "scratch": str(root), "root": str(destination)})
            finally:
                os.umask(previous)
            for path in ("bin", "bin/busybox", "lib", f"lib/ld-musl-{platform.machine()}.so.1", "opt"):
                self.assertEqual((destination / path).stat().st_mode & 0o7777, 0o755, path)
            for path in ("tmp", "var/tmp"):
                self.assertEqual((destination / path).stat().st_mode & 0o7777, 0o1777, path)
            self.assertEqual((destination / "etc/shadow").stat().st_mode & 0o7777, 0o600)
            self.assertTrue((destination / "bin/sh").is_symlink())

    def test_shell_failure_keeps_original_error_when_bounded_public_metadata_probe_fails(self):
        failed = MagicMock()
        failed.wait.return_value = (255, "cannot start sh: Permission denied")
        diagnostic = MagicMock()
        diagnostic.wait.side_effect = [AssertionError("metadata timeout"), (-9, "")]
        with patch.object(mount_permissions, "Shell", side_effect=[failed, diagnostic]) as shells:
            with self.assertRaises(AssertionError) as error:
                mount_permissions.shell(None, "vm", "private workload command", "mount-owner")
        self.assertEqual(error.exception.args[0][:2], failed.wait.return_value)
        self.assertIn("metadata timeout", error.exception.args[0][3])
        diagnostic.process.kill.assert_called_once_with()
        self.assertEqual([call.kwargs for call in diagnostic.wait.call_args_list], [{"timeout": 10}, {"timeout": 5}])
        command = shells.call_args_list[1].args[1]
        self.assertEqual(command[:6], ["vm", "--user", "root", "--", "sh", "-c"])
        self.assertIn("stat -c", command[6])
        self.assertNotIn("shadow", command[6])
        self.assertNotIn("private workload command", command[6])


if __name__ == "__main__":
    unittest.main()
