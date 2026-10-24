"""Ordered exceptions through real guest scans and live catalog updates."""
import os

from .harness import wait_for


RULES = ["ios/build", "!ios/build/device-testing.zip"]
INITIAL_CHECK = """
[ "$(cat /workspace/ios/build/device-testing.zip)" = artifact ]
[ ! -e /workspace/ios/build/large.bin ]
[ ! -e /workspace/ios/build/unrelated ]
"""


def seed(source, uid):
    build = source / "ios/build"
    (build / "unrelated").mkdir(parents=True)
    (build / "device-testing.zip").write_text("artifact\n")
    (build / "unrelated/private").write_text("hidden\n")
    with (build / "large.bin").open("wb") as file:
        file.truncate(64 * 1024 * 1024)
    for path in (source / "ios", build, *build.rglob("*")):
        os.chown(path, uid, uid)
        path.chmod(0o755 if path.is_dir() else 0o600)


def verify_live(harness, vm, mount_id, source):
    from .cli_shell import Shell

    def shell(script):
        code, output = Shell(harness, [vm, "--", "sh", "-c", "set -eu\n" + script]).wait()
        return code == 0, output

    artifact = source / "ios/build/device-testing.zip"
    success, output = shell(INITIAL_CHECK + "printf 'guest-update\\n' > /workspace/ios/build/device-testing.zip")
    assert success, output
    wait_for("exception guest write reaches host", lambda: artifact.read_text() == "guest-update\n")

    def update(rules):
        current = harness.request("GET", f"/v1/mounts/{mount_id}")
        change = {key: value for key, value in current.items()
                  if key not in ("id", "owner_id", "attachments", "grants", "can_write")}
        change["ignore"] = rules
        result = harness.request("PUT", f"/v1/mounts/{mount_id}", change)
        assert result["revision"] == current["revision"] + 1, result

    update(["ios/build"])
    success, output = shell("rm /workspace/ios/build/device-testing.zip; "
                            "printf 'hidden\\n' > /workspace/ios/build/guest-private")
    assert success, output
    update(RULES)
    wait_for("reopened exception restores host artifact without replaying hidden deletion",
             lambda: shell('test "$(cat /workspace/ios/build/device-testing.zip)" = guest-update')[0])
    assert artifact.read_text() == "guest-update\n"
    assert not (source / "ios/build/guest-private").exists()
    success, output = shell("rm /workspace/ios/build/device-testing.zip")
    assert success, output
    wait_for("selected guest deletion reaches host", lambda: not artifact.exists())
    assert (source / "ios/build/large.bin").stat().st_size == 64 * 1024 * 1024
    print("PASS mount exceptions: excluded large build output, ZIP in both directions, "
          "live exception removal and restoration without stale deletion", flush=True)
