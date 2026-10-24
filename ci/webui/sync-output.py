#!/usr/bin/env python3
"""Publish a generated UI tree without touching unchanged embedded inputs."""
import filecmp
import os
from pathlib import Path
import stat
import sys


def inventory(root):
    if not root.exists() and not root.is_symlink():
        return {}
    if root.is_symlink() or not root.is_dir():
        raise ValueError(f'Expected a regular directory: {root}')
    entries = {}
    for directory, folders, files in os.walk(root, followlinks=False):
        for name in folders + files:
            path = Path(directory) / name
            mode = path.lstat().st_mode
            if not (stat.S_ISDIR(mode) or stat.S_ISREG(mode)):
                raise ValueError(f'UI bundles require regular files and directories: {path}')
            entries[path.relative_to(root)] = 'directory' if stat.S_ISDIR(mode) else 'file'
    return entries


def publish(source, destination):
    source = source.absolute()
    destination = destination.absolute()
    if source == destination or source in destination.parents or destination in source.parents:
        raise ValueError('UI staging and destination directories must be separate')
    incoming = inventory(source)
    existing = inventory(destination)
    if incoming.get(Path('index.html')) != 'file':
        raise ValueError('Generated UI must contain index.html')
    # Plan comparisons before mutating the old tree, including symlink validation.
    changed = [name for name, kind in incoming.items() if kind == 'file'
               and (existing.get(name) != 'file'
                    or not filecmp.cmp(source / name, destination / name, shallow=False))]
    removed = [name for name, kind in existing.items() if incoming.get(name) != kind]
    for name in sorted(removed, key=lambda path: len(path.parts), reverse=True):
        path = destination / name
        if path.is_dir():
            path.rmdir()
        else:
            path.unlink()
    destination.mkdir(parents=True, exist_ok=True)
    for name, kind in sorted(incoming.items(), key=lambda entry: len(entry[0].parts)):
        if kind == 'directory':
            (destination / name).mkdir(exist_ok=True)
    for name in changed:
        # Staging is alongside the destination, so each replacement is atomic.
        os.replace(source / name, destination / name)


if __name__ == '__main__':
    if len(sys.argv) != 3:
        raise SystemExit('Usage: sync-output.py STAGING DESTINATION')
    try:
        publish(Path(sys.argv[1]), Path(sys.argv[2]))
    except (OSError, ValueError) as error:
        raise SystemExit(str(error)) from error
