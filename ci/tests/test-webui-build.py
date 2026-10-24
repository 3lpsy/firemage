#!/usr/bin/env python3
"""Verify UI regeneration preserves warm inputs and publishes real changes."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]


class WebuiBuildTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        for name in ('ci/webui/build.sh', 'ci/webui/sync-output.py', 'ci/build/cargo.sh', 'ci/build/cargo-paths.py'):
            target = self.root / name
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / name, target)
        (self.root / 'Cargo.lock').write_text('name = "wasm-bindgen"\nversion = "0.2.125"\n')
        self.app = self.root / 'webui/app'
        (self.app / 'assets/nested').mkdir(parents=True)
        for name, value in {'index.html': '<html>UI</html>', 'bootstrap.js': 'boot',
                            'assets/nested/style.css': 'body { color: white; }'}.items():
            (self.app / name).write_text(value)
        tools = self.root / 'tools'
        tools.mkdir()
        (tools / 'cargo').write_text('#!/bin/sh\nexit 0\n')
        (tools / 'wasm-bindgen').write_text('''#!/usr/bin/env python3
import os, sys
from pathlib import Path
if '--version' in sys.argv:
    print('wasm-bindgen 0.2.125')
    sys.exit(0)
output = Path(sys.argv[sys.argv.index('--out-dir') + 1])
(output / 'firemage.js').write_text(os.environ.get('BINDINGS', 'bindings'))
(output / 'firemage_bg.wasm').write_bytes(b'wasm')
if os.environ.get('BINDGEN_FAIL'):
    sys.exit(42)
''')
        for tool in tools.iterdir():
            tool.chmod(0o755)
        self.env = dict(os.environ, PATH=f'{tools}:{os.environ["PATH"]}',
                        FIREMAGE_DEPENDENCY_INDEX='sparse+https://proxy.example/crates/')
        self.output = self.root / 'dist/webui'

    def build(self, **environment):
        return subprocess.run(['bash', 'ci/webui/build.sh'], cwd=self.root,
                              env=dict(self.env, **environment), capture_output=True, text=True)

    def snapshot(self):
        paths = [self.output, *self.output.rglob('*')]
        return {str(path.relative_to(self.output)): (path.stat().st_mtime_ns,
                path.read_bytes() if path.is_file() else None) for path in paths}

    def test_unchanged_bundle_preserves_file_and_directory_mtimes(self):
        result = self.build()
        self.assertEqual(result.returncode, 0, result.stderr)
        # An old timestamp makes accidental rewrites visible without sleeping.
        for path in [self.output, *self.output.rglob('*')]:
            os.utime(path, ns=(1_000_000_000, 1_000_000_000))
        before = self.snapshot()
        result = self.build()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(before, self.snapshot())

    def test_changed_and_deleted_assets_publish_without_touching_other_files(self):
        self.assertEqual(self.build().returncode, 0)
        untouched = self.output / 'index.html'
        stamp = untouched.stat().st_mtime_ns
        os.utime(self.output / 'firemage.js', ns=(1_000_000_000, 1_000_000_000))
        shutil.rmtree(self.app / 'assets/nested')
        (self.app / 'assets/new.css').write_text('updated style')
        result = self.build(BINDINGS='changed bindings')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((self.output / 'firemage.js').read_text(), 'changed bindings')
        self.assertGreater((self.output / 'firemage.js').stat().st_mtime_ns, 1_000_000_000)
        self.assertEqual((self.output / 'assets/new.css').read_text(), 'updated style')
        self.assertFalse((self.output / 'assets/nested').exists())
        self.assertEqual(untouched.stat().st_mtime_ns, stamp)

    def test_failed_generation_keeps_the_previous_bundle(self):
        self.assertEqual(self.build().returncode, 0)
        before = self.snapshot()
        result = self.build(BINDINGS='partial output', BINDGEN_FAIL='1')
        self.assertEqual(result.returncode, 42)
        self.assertEqual(before, self.snapshot())
        self.assertEqual(list((self.root / 'dist').glob('.webui.*')), [])

    def test_destination_symlink_fails_before_replacing_other_files(self):
        self.assertEqual(self.build().returncode, 0)
        target = self.output / 'assets/nested/style.css'
        target.unlink()
        target.symlink_to(self.app / 'index.html')
        previous = (self.output / 'firemage.js').read_bytes()
        result = self.build(BINDINGS='changed bindings')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('regular files', result.stderr)
        self.assertTrue(target.is_symlink())
        self.assertEqual((self.output / 'firemage.js').read_bytes(), previous)


if __name__ == '__main__':
    unittest.main()
