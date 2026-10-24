#!/usr/bin/env python3
"""Reject unstripped native release binaries and private build paths."""
import os
from pathlib import Path
import struct
import sys
from urllib.parse import urlsplit


def validate(data, forbidden):
    if len(data) < 64 or data[:7] != b'\x7fELF\x02\x01\x01':
        raise ValueError('expected ELF64 little-endian executable')
    offset = struct.unpack_from('<Q', data, 40)[0]
    size, count, names = struct.unpack_from('<HHH', data, 58)
    if size != 64 or not 0 < count <= 65535 or names >= count or offset + size * count > len(data):
        raise ValueError('invalid ELF section table')
    headers = [struct.unpack_from('<IIQQQQIIQQ', data, offset + size * index) for index in range(count)]
    start, length = headers[names][4:6]
    if start + length > len(data):
        raise ValueError('invalid ELF section names')
    strings = data[start:start + length]
    for header in headers:
        name = strings[header[0]:].split(b'\0', 1)[0]
        if header[1] == 2 or name.startswith((b'.debug_', b'.zdebug_')):
            raise ValueError('release binary contains symbols or debug sections')
    for label, value in forbidden.items():
        if value and value.encode() in data:
            raise ValueError(f'release binary contains {label}')


def private_paths(environment, root):
    index = environment.get('FIREMAGE_DEPENDENCY_INDEX', environment.get('CARGO_REGISTRIES_CHILLED_PROXY_INDEX', ''))
    host = urlsplit(index.removeprefix('sparse+')).hostname
    paths = {'checkout path': str(root.resolve()),
             'Cargo home path': str(Path(environment.get('CARGO_HOME', Path.home() / '.cargo')).resolve())}
    if host and host not in ('index.crates.io', 'crates.io'):
        paths['dependency proxy hostname'] = host
    return paths


if __name__ == '__main__':
    try:
        if len(sys.argv) < 2:
            raise ValueError('supply release binary paths')
        forbidden = private_paths(os.environ, Path.cwd())
        for argument in sys.argv[1:]:
            validate(Path(argument).read_bytes(), forbidden)
            print(f'Verified stripped release: {Path(argument).name}')
    except (ValueError, OSError, struct.error) as error:
        sys.exit(f'Invalid release binary: {error}')
