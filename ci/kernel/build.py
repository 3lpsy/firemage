"""Build and record the exact optional hardware kernel used by infrastructure tests."""
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.request

ROOT = Path(__file__).resolve().parents[2]
PROFILE = ROOT / 'ci/kernel/hardware.config'
PINS = ROOT / 'ci/kernel/source.json'


def digest(path):
    with Path(path).open('rb') as source:
        return hashlib.file_digest(source, 'sha256').hexdigest()


def command(args, **kwargs):
    print('+ ' + ' '.join(map(str, args)), flush=True)
    subprocess.run(list(map(str, args)), check=True, **kwargs)


def version(tool):
    return subprocess.check_output([tool, '--version'], text=True).splitlines()[0]


def download(url, checksum, destination):
    if destination.is_file() and digest(destination) == checksum:
        return
    temporary = destination.with_suffix(destination.suffix + '.partial')
    try:
        with urllib.request.urlopen(url, timeout=60) as response, temporary.open('wb') as output:
            shutil.copyfileobj(response, output)
        if digest(temporary) != checksum:
            raise ValueError(f'Checksum mismatch for {destination.name}')
        temporary.replace(destination)
    finally:
        temporary.unlink(missing_ok=True)


def configuration(path):
    values = {}
    for line in path.read_text().splitlines():
        if match := re.fullmatch(r'(CONFIG_\w+)=(.*)', line):
            values[match[1]] = match[2]
        elif match := re.fullmatch(r'# (CONFIG_\w+) is not set', line):
            values[match[1]] = 'n'
    return values


def ensure_configuration(path):
    actual = configuration(path)
    failures = [f'{key}: expected {value}, got {actual.get(key, "absent")}'
                for key, value in configuration(PROFILE).items()
                if actual.get(key, 'n') != value]
    if failures:
        raise ValueError('Hardware kernel configuration mismatch:\n' + '\n'.join(failures))
    if any(value == 'm' for value in actual.values()):
        raise ValueError('Hardware kernel must not depend on loadable modules')


def prepare(cache, pins):
    archive = cache / f'linux-{pins["version"]}.tar.xz'
    baseline = cache / 'firecracker.config'
    download(pins['source_url'], pins['source_sha256'], archive)
    download(pins['baseline_url'], pins['baseline_sha256'], baseline)
    source = cache / f'linux-{pins["version"]}'
    marker = source / '.firemage-source-sha256'
    if not marker.is_file() or marker.read_text().strip() != pins['source_sha256']:
        if source.exists():
            raise ValueError('Unverified kernel source directory; use a fresh kernel build directory')
        with tempfile.TemporaryDirectory(dir=cache, prefix='extract-') as temporary:
            with tarfile.open(archive, 'r:xz') as package:
                if any(Path(member.name).parts[0] != source.name for member in package):
                    raise ValueError('Unexpected kernel archive root')
                package.extractall(temporary, filter='data')
            extracted = Path(temporary) / source.name
            (extracted / marker.name).write_text(pins['source_sha256'] + '\n')
            extracted.replace(source)
    return source, baseline


def build(output):
    pins = json.loads(PINS.read_text())
    recipe_sha = digest(__file__)
    profile_sha = digest(PROFILE)
    jobs = int(os.environ.get('FIREMAGE_KERNEL_BUILD_JOBS', '2'))
    if not 1 <= jobs <= 64:
        raise ValueError('FIREMAGE_KERNEL_BUILD_JOBS must be between 1 and 64')
    compiler = os.environ.get('CC', 'gcc')
    for tool in (compiler, 'make', 'ld', 'flex', 'bison', 'bc'):
        if not shutil.which(tool):
            raise ValueError(f'Missing kernel build prerequisite: {tool}')
    toolchain = os.environ.get('FIREMAGE_TOOLCHAIN_IMAGE')
    if toolchain and not re.fullmatch(r'.+@sha256:[a-f0-9]{64}', toolchain):
        raise ValueError('FIREMAGE_TOOLCHAIN_IMAGE must use an immutable image digest')
    if os.environ.get('GITHUB_ACTIONS') == 'true' and not toolchain:
        raise ValueError('CI kernel builds require FIREMAGE_TOOLCHAIN_IMAGE provenance')
    cache = Path(os.environ.get('FIREMAGE_KERNEL_BUILD_DIR', ROOT / 'target/hardware-kernel')).resolve()
    cache.mkdir(parents=True, exist_ok=True)
    output.mkdir(parents=True, exist_ok=True)
    with (cache / 'build.lock').open('w') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        # A previous completion receipt must not survive a failed rebuild.
        (output / 'SHA256SUMS').unlink(missing_ok=True)
        source, baseline = prepare(cache, pins)
        obj = cache / 'objects'
        obj.mkdir(exist_ok=True)
        tools = {tool: version(tool) for tool in (compiler, 'make', 'ld', 'flex', 'bison', 'bc')}
        fingerprint = dict(source=pins, profile=profile_sha, recipe=recipe_sha,
                           toolchain=toolchain, tools=tools)
        stamp = obj / '.firemage-build-inputs.json'
        if any(obj.iterdir()) and (not stamp.is_file() or json.loads(stamp.read_text()) != fingerprint):
            command(['make', '-C', source, f'O={obj}', 'ARCH=x86_64', 'clean'])
        stamp.write_text(json.dumps(fingerprint, sort_keys=True) + '\n')
        env = dict(os.environ, ARCH='x86_64', CC=compiler, HOSTCC=compiler,
                   CROSS_COMPILE='', LLVM='', LD='ld', HOSTLD='ld', KBUILD_BUILD_USER='firemage',
                   KBUILD_BUILD_HOST='builder', KBUILD_BUILD_VERSION='1',
                   KBUILD_BUILD_TIMESTAMP='Thu Jan 1 00:00:00 UTC 1970', SOURCE_DATE_EPOCH='0')
        command(['bash', source / 'scripts/kconfig/merge_config.sh', '-m', '-O', obj,
                 baseline, PROFILE], env=env)
        make = ['make', '-C', source, f'O={obj}', 'ARCH=x86_64', f'CC={compiler}']
        command([*make, 'olddefconfig'], env=env)
        ensure_configuration(obj / '.config')
        command([*make, f'-j{jobs}', 'vmlinux'], env=env)
        ensure_configuration(obj / '.config')
        if digest(__file__) != recipe_sha or digest(PROFILE) != profile_sha:
            raise ValueError('Kernel build inputs changed during compilation; rebuild before publication')
        kernel_release = (obj / 'include/config/kernel.release').read_text().strip()
        if kernel_release != pins['version'] + '-firemage-hardware':
            raise ValueError(f'Unexpected kernel release: {kernel_release}')
        with (obj / 'vmlinux').open('rb') as kernel:
            data = kernel.read(20)
        if data[:6] != b'\x7fELF\x02\x01' or int.from_bytes(data[18:20], 'little') != 62:
            raise ValueError('Expected an uncompressed x86_64 ELF kernel')
        if (obj / 'vmlinux').stat().st_size > 128 * 1024 * 1024:
            raise ValueError('Hardware kernel exceeds kernel catalog size limit')
        for original, name in ((obj / 'vmlinux', 'vmlinux'), (obj / '.config', 'config')):
            temporary = output / (name + '.partial')
            shutil.copyfile(original, temporary)
            temporary.replace(output / name)
        revision = subprocess.check_output(['git', '-C', str(ROOT), 'rev-parse', 'HEAD'], text=True).strip()
        metadata = dict(schema=1, architecture='x86_64', kernel_release=kernel_release,
                        repository_revision=revision,
                        source=pins, toolchain_digest=toolchain.rsplit('@', 1)[1] if toolchain else None,
                        tools=tools, recipe_sha256=recipe_sha, profile_sha256=profile_sha,
                        files={name: digest(output / name) for name in ('vmlinux', 'config')})
        (output / 'build.json').write_text(json.dumps(metadata, indent=2, sort_keys=True) + '\n')
        checksums = ''.join(f'{digest(output / name)}  {name}\n' for name in ('vmlinux', 'config', 'build.json'))
        (output / 'SHA256SUMS').write_text(checksums)
        print(f'Hardware kernel: {output / "vmlinux"}', flush=True)


if __name__ == '__main__':
    if len(sys.argv) != 2:
        raise SystemExit('usage: build.py OUTPUT_DIRECTORY')
    build(Path(sys.argv[1]).resolve())
