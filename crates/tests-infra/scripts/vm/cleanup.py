"""Dispose fixture resources through Firemage's verified ownership checks."""
from pathlib import Path
import shutil
import subprocess

from .security import cleanup_cgroup


def dispose(harness):
    """Keep the data-directory inode and logs when owned resource disposal fails."""
    if harness.data.exists():
        harness.results.mkdir(parents=True, exist_ok=True)
        log = harness.results / "vm-cleanup.log"
        try:
            with log.open("wb") as output:
                subprocess.run([
                    harness.binary, "direct", "--data-dir", harness.data,
                    *harness.runtime_arguments(), "dispose", "--yes", "--force",
                ], env=harness.env, stdout=output, stderr=output, timeout=450, check=True)
        except (OSError, subprocess.SubprocessError) as error:
            raise AssertionError(
                f"Fixture disposal failed; retained {harness.directory}; inspect {log}"
            ) from error
    for parent in (harness.cgroup_parent, harness.cgroup_parent + "-services"):
        cleanup_cgroup(parent)
        if (Path("/sys/fs/cgroup") / parent).exists():
            raise AssertionError(f"Fixture cgroup {parent} remains; retained {harness.directory}")
    shutil.rmtree(harness.directory)
