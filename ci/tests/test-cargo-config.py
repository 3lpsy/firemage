#!/usr/bin/env python3
"""Validate the Cargo configuration written into the shared toolchain."""
import os
import importlib.util
import json
from pathlib import Path
import shlex
import shutil
import subprocess
import tempfile
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[2]


def load(name):
    spec = importlib.util.spec_from_file_location(name.replace('-', '_'), ROOT / f'ci/build/{name}.py')
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


paths = load('cargo-paths')
release = load('validate-release')


class CargoConfigTests(unittest.TestCase):
    def test_wrapper_reuses_existing_proxy_alias(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            home = root / 'cargo-home'
            home.mkdir()
            index = 'sparse+https://deps.example.invalid/index/'
            (home / 'config.toml').write_text(
                '[source.crates-io]\nreplace-with="existing-proxy"\n'
                f'[source.existing-proxy]\nregistry={json.dumps(index)}\n')
            (root / 'Cargo.toml').write_text(
                '[package]\nname="proxy-check"\nversion="0.1.0"\n'
                '[dependencies]\nexample="1"\n[lib]\npath="lib.rs"\n')
            (root / 'lib.rs').write_text('')
            env = dict(os.environ, CARGO_HOME=str(home))
            self.assertEqual(paths.proxy_source(index, env, root, []), 'existing-proxy')
            result = subprocess.run(['python3', str(ROOT / 'ci/build/cargo-paths.py'), index,
                                     'generate-lockfile', '--offline'], cwd=root, env=env,
                                    capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('no matching package named `example`', result.stderr)
            self.assertNotIn('already defined', result.stderr)
            override = root / 'override.toml'
            override.write_text(f'[source.existing-proxy]\nregistry="sparse+https://other.invalid/"\n'
                                f'[source.local-proxy]\nregistry={json.dumps(index)}\n')
            self.assertEqual(paths.proxy_source(index, env, root, ['--config', str(override)]), 'local-proxy')

    def test_development_commands_do_not_fetch_or_change_compiler_flags(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            cargo = root / 'cargo'
            cargo.write_text('#!/usr/bin/env python3\nimport json, os, sys\n'
                             'print(json.dumps({"args":sys.argv[1:],"flags":'
                             '{k:os.environ.get(k) for k in ("RUSTFLAGS","CARGO_ENCODED_RUSTFLAGS","CFLAGS")}}))\n')
            cargo.chmod(0o755)
            env = dict(os.environ, PATH=f'{root}:{os.environ["PATH"]}', RUSTFLAGS='-C debuginfo=1',
                       CARGO_ENCODED_RUSTFLAGS='', CFLAGS='-Og')
            for args in (['build'], ['check'], ['test'], ['build', '--profile', 'dev'], ['build', '--profile=dev']):
                with self.subTest(args=args):
                    result = subprocess.run(['python3', str(ROOT / 'ci/build/cargo-paths.py'),
                                             'sparse+https://deps.example.invalid/index/', *args],
                                            env=env, capture_output=True, text=True, check=True)
                    call = json.loads(result.stdout)
                    self.assertEqual(call['args'][-len(args):], args)
                    self.assertEqual(call['flags'], {key:env[key] for key in call['flags']})

    def test_flags_preserve_static_linking_and_literal_paths(self):
        with tempfile.TemporaryDirectory(prefix='cargo paths ') as directory:
            root = Path(directory)
            env = paths.build_environment({'CARGO_HOME': str(root / 'cargo'),
                                           'CARGO_ENCODED_RUSTFLAGS': '-C\x1ftarget-feature=+crt-static',
                                           'RUSTFLAGS': 'ignored', 'CFLAGS': '-O2'}, root)
            self.assertEqual(env['CARGO_ENCODED_RUSTFLAGS'].split('\x1f')[:2], ['-C', 'target-feature=+crt-static'])
            self.assertNotIn('RUSTFLAGS', env)
            self.assertEqual(paths.release_fetch(['build', '--release', '--target=x86_64-unknown-linux-gnu', '--offline']),
                             ['fetch', '--locked', '--target=x86_64-unknown-linux-gnu', '--offline'])
            self.assertIsNone(paths.release_fetch(['check', '--workspace']))

    def test_release_hides_dependency_paths_and_strips_symbols(self):
        with tempfile.TemporaryDirectory(prefix='private checkout ') as directory:
            root = Path(directory)
            project = root / 'project'
            home = root / 'cargo'
            dependency = home / 'registry/src/deps.example.invalid-123/example'
            dependency.mkdir(parents=True)
            (dependency / 'Cargo.toml').write_text('[package]\nname="example"\nversion="0.1.0"\n[lib]\npath="lib.rs"\n')
            (dependency / 'lib.rs').write_text('pub fn source() -> &\'static str { file!() }\n')
            (project / 'src').mkdir(parents=True)
            (project / 'ci/build').mkdir(parents=True)
            for name in ('cargo.sh', 'cargo-paths.py'):
                shutil.copy(ROOT / f'ci/build/{name}', project / f'ci/build/{name}')
            strip = tomllib.loads((ROOT / 'Cargo.toml').read_text())['profile']['release']['strip']
            (project / 'Cargo.toml').write_text('[package]\nname="path-check"\nversion="0.1.0"\n'
                f'[dependencies]\nexample={{path={json.dumps(str(dependency))}}}\n[profile.release]\nstrip={json.dumps(strip)}\n')
            (project / 'src/main.rs').write_text('fn main() { println!("{}", example::source()); }\n')
            env = {key: value for key, value in os.environ.items()
                   if not key.startswith(('CARGO_', 'RUSTFLAGS', 'RUSTC_WRAPPER', 'CFLAGS', 'CXXFLAGS'))}
            env.update(CARGO_HOME=str(home), FIREMAGE_BUILDING_GUEST='1',
                       FIREMAGE_DEPENDENCY_INDEX='sparse+https://deps.example.invalid/index/')
            for command in (['generate-lockfile', '--offline'], ['build', '--release', '--locked', '--offline']):
                result = subprocess.run(['bash', 'ci/build/cargo.sh', *command], cwd=project, env=env,
                                        capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stderr)
            binary = project / 'target/release/path-check'
            self.assertEqual(subprocess.check_output([str(binary)], text=True).strip(), '/cargo/registry/src/example/lib.rs')
            source = dependency / 'source.c'
            source.write_text('#include <stdio.h>\nint main(void) { puts(__FILE__); return 0; }\n')
            native = project / 'native'
            mapped = paths.build_environment(env, project)
            subprocess.run(['cc', *shlex.split(mapped['CFLAGS']), str(source), '-o', str(native)], check=True)
            self.assertEqual(subprocess.check_output([str(native)], text=True).strip(), '/cargo/registry/src/example/source.c')
            data = binary.read_bytes()
            forbidden = release.private_paths(env, project)
            release.validate(data, forbidden)
            with self.assertRaisesRegex(ValueError, 'dependency proxy hostname'):
                release.validate(data + b'deps.example.invalid', forbidden)
            unstripped = project / 'unstripped'
            result = subprocess.run(['rustc', '-o', str(unstripped), '-'], input='fn main() {}',
                                    env=env, text=True, capture_output=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            with self.assertRaisesRegex(ValueError, 'symbols'):
                release.validate(unstripped.read_bytes(), forbidden)

    def test_proxy_is_the_only_crates_io_source(self):
        with tempfile.TemporaryDirectory(dir=ROOT / 'target') as directory:
            index = 'sparse+https://deps.example.com/crates/index/'
            result = subprocess.run(['python3', str(ROOT / 'ci/build/configure-cargo.py')],
                                    env=dict(os.environ, CARGO_HOME=directory, DEPENDENCY_INDEX=index),
                                    capture_output=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            config = tomllib.loads((Path(directory) / 'config.toml').read_text())
            self.assertEqual(config['source']['crates-io']['replace-with'], 'firemage-proxy')
            self.assertEqual(config['source']['firemage-proxy']['registry'], index)

    def test_invalid_or_credential_bearing_proxy_never_writes_config(self):
        for index in ('', 'https://deps.example.com/', 'sparse+http://deps.example.com/',
                      'sparse+https://secret@deps.example.com/', 'sparse+https://deps.example.com',
                      'sparse+https://deps.example.com/\n'):
            with self.subTest(index=index), tempfile.TemporaryDirectory(dir=ROOT / 'target') as directory:
                result = subprocess.run(['python3', str(ROOT / 'ci/build/configure-cargo.py')],
                                        env=dict(os.environ, CARGO_HOME=directory, DEPENDENCY_INDEX=index),
                                        capture_output=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertFalse((Path(directory) / 'config.toml').exists())


if __name__ == '__main__':
    unittest.main()
