#!/usr/bin/env python3
"""Remap release build paths without changing development compiler flags."""
import os
import json
from pathlib import Path
import shlex
import subprocess
import sys
import tomllib


def proxy_source(index, environment, root, args):
    """Reuse Cargo's configured registry name to avoid duplicate source definitions."""
    home = Path(environment.get('CARGO_HOME', Path.home() / '.cargo')).resolve()
    directories = [home, *(parent / '.cargo' for parent in reversed((root, *root.parents)))]
    configs = []
    for directory in directories:
        path = directory / 'config'
        if not path.is_file():
            path = directory / 'config.toml'
        if path.is_file():
            configs.append(tomllib.loads(path.read_text()))
    options = iter(args)
    for option in options:
        if option == '--config':
            value = next(options)
        elif option.startswith('--config='):
            value = option.split('=', 1)[1]
        else:
            continue
        path = Path(value)
        configs.append(tomllib.loads(path.read_text() if '=' not in value else value))
    sources = {}
    for config in configs:
        for name, value in config.get('source', {}).items():
            sources.setdefault(name, {}).update(value)
    for name, value in sources.items():
        if value.get('registry') == index and not value.get('replace-with'):
            return name
    return 'firemage-proxy'


def build_environment(environment, root):
    env = dict(environment)
    home = Path(env.get('CARGO_HOME', Path.home() / '.cargo')).resolve()
    target = Path(env.get('CARGO_TARGET_DIR', root / 'target')).resolve()
    mappings = {root: '/src/firemage', home: '/cargo', target: '/target'}
    for source in (home / 'registry/src').glob('*'):
        if source.is_dir():
            mappings[source.resolve()] = '/cargo/registry/src'
    for source in (home / 'git/checkouts').glob('*'):
        if source.is_dir():
            mappings[source.resolve()] = '/cargo/git'
    # Rust uses the last matching prefix, so specific registry roots come last.
    prefixes = [f'{source}={destination}' for source, destination in
                sorted(mappings.items(), key=lambda item: (len(str(item[0])), str(item[0])))]
    flags = ([flag for flag in env['CARGO_ENCODED_RUSTFLAGS'].split('\x1f') if flag]
             if 'CARGO_ENCODED_RUSTFLAGS' in env else env.get('RUSTFLAGS', '').split())
    env['CARGO_ENCODED_RUSTFLAGS'] = '\x1f'.join(flags + [f'--remap-path-prefix={value}' for value in prefixes])
    env.pop('RUSTFLAGS', None)
    for name in ('CFLAGS', 'CXXFLAGS'):
        flags = shlex.split(env.get(name, '')) if env.get('CC_SHELL_ESCAPED_FLAGS') else env.get(name, '').split()
        env[name] = shlex.join(flags + [f'-ffile-prefix-map={value}' for value in prefixes])
    env['CC_SHELL_ESCAPED_FLAGS'] = '1'
    return env


def release_fetch(args):
    profiles = [value.split('=', 1)[1] for value in args if value.startswith('--profile=')]
    profiles.extend(args[index + 1] for index, value in enumerate(args[:-1]) if value == '--profile')
    if not args or args[0] != 'build' or not ('--release' in args or
            any(profile in ('release', 'wasm-release') for profile in profiles)):
        return None
    result = ['fetch', '--locked']
    options = iter(args[1:])
    for option in options:
        if option in ('--manifest-path', '--target', '--config'):
            result.extend([option, next(options)])
        elif option in ('--offline', '--frozen') or option.startswith(('--manifest-path=', '--target=', '--config=')):
            result.append(option)
    return result


def main():
    index, *args = sys.argv[1:]
    source = proxy_source(index, os.environ, Path.cwd().resolve(), args)
    cargo = ['cargo', '--config', f'source.crates-io.replace-with={json.dumps(source)}',
             '--config', f'source.{json.dumps(source)}.registry={json.dumps(index)}']
    fetch = release_fetch(args)
    if not fetch:
        os.execvp('cargo', cargo + args)
    # Populate registry roots before deriving maps, including on a cold build.
    subprocess.run(cargo + fetch, check=True)
    os.execvpe('cargo', cargo + args, build_environment(os.environ, Path.cwd().resolve()))


if __name__ == '__main__':
    main()
