"""Collect known VM and job logs under names accepted by the report archiver."""
import shutil
from uuid import UUID

STREAMS = ("serial", "firecracker", "firecracker-stderr", "console")


def _directories(root):
    if not root.is_dir() or root.is_symlink():
        return
    for path in root.iterdir():
        try:
            valid = str(UUID(path.name)) == path.name
        except ValueError:
            continue
        if valid and path.is_dir() and not path.is_symlink():
            yield path


def preserve(data, results, direct=False):
    if not results.is_dir():
        return
    for vm in _directories(data / "vms"):
        sources = [(vm, "dvm" if direct else "vm")]
        sources.extend((run, "drun" if direct else "run")
                       for run in _directories(vm / "runs"))
        for directory, prefix in sources:
            for stream in STREAMS:
                source = directory / f"{stream}.log"
                if source.is_symlink() or not source.is_file():
                    continue
                destination = results / f"{prefix}-{directory.name}-{stream}.log"
                try:
                    shutil.copyfile(source, destination)
                    destination.chmod(0o644)
                except OSError as error:
                    print(f"Unable to preserve {destination.name}: {error}", flush=True)
