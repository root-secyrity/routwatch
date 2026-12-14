"""Exercise routing against real Git diffs without building Rust."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().with_name('check-changes.py')


class Routes(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.git('init', '-q')
        self.put('README.md', 'base')
        self.put('src/lib.rs', 'base')
        self.commit()
        self.git('update-ref', 'refs/remotes/origin/main', 'HEAD')
        self.base = self.git('rev-parse', 'HEAD').strip()

    def git(self, *args):
        return subprocess.check_output(['git', *args], cwd=self.root, text=True)

    def put(self, name, text='changed'):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text + '\n')

    def commit(self):
        self.git('add', '.')
        self.git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid',
                 '-c', 'commit.gpgsign=false', 'commit', '-qm', 'fixture')

    def check(self, *args, fails=False, **env):
        result = subprocess.run([sys.executable, SCRIPT, *args], cwd=self.root,
                                env={**os.environ, **env}, text=True, capture_output=True)
        self.assertEqual(result.returncode != 0, fails, result)
        return result.stdout + result.stderr

    def test_local(self):
        self.assertIn('NONE', self.check())
        self.put('README.md', '[link](src/lib.rs)')
        self.assertIn('LIGHT', self.check())
        self.put('README.md', '[link](missing)')
        self.assertIn('missing', self.check(fails=True))
        self.put('README.md', 'text')
        self.commit()
        self.assertIn('LIGHT', self.check())
        self.put('src/lib.rs')
        self.git('add', 'src/lib.rs')
        self.put('src/lib.rs', 'base')
        self.assertIn('FULL', self.check('--list'))

    def test_targets(self):
        for name, target in [('docs/contracts.md', 'contracts'), ('packaging/PKGBUILD', 'recipe'),
                             ('.prowl/config.toml', 'tools'), ('scripts/build-assets.sh', 'assets')]:
            self.put(name)
            result = self.check('--list')
            self.assertIn('TARGETED', result)
            self.assertIn(target, result)
        self.put('odd\nname')
        result = self.check('--list')
        for word in ('FULL', 'recipe', 'tools', 'assets'):
            self.assertIn(word, result)

    def test_target_execution(self):
        self.put('.prowl/config.toml', 'enabled = true')
        self.assertIn('TARGETED', self.check())
        self.put('.prowl/config.toml', 'enabled =')
        self.check(fails=True)
        self.put('.prowl/config.toml', 'enabled = true')
        self.put('scripts/build-assets.sh', 'if')
        self.commit()
        output = self.root / 'out'
        env = dict(CHANGE_BASE=self.base, GITHUB_OUTPUT=str(output))
        self.check('--ci', fails=True, **env)
        output.unlink()
        self.put('scripts/build-assets.sh', 'true')
        self.commit()
        self.check('--ci', **env)
        self.assertEqual(output.read_text().splitlines(), ['level=TARGETED', 'assets=true'])

    def test_rename(self):
        self.git('mv', 'src/lib.rs', 'CHANGELOG.md')
        self.commit()
        self.assertIn('FULL', self.check('--list'))

    def test_event(self):
        self.put('README.md')
        self.commit()
        output = self.root / 'out'
        for base, expected in [(self.base, 'LIGHT'), ('0' * 40, 'FULL'), ('', 'FULL')]:
            self.check('--ci', CHANGE_BASE=base, GITHUB_OUTPUT=str(output))
            self.assertIn('level=' + expected, output.read_text().splitlines())
            output.unlink()

    def test_workflow(self):
        ci = (SCRIPT.parents[1] / '.github/workflows/ci.yml').read_text()
        for token in ('github.event.pull_request.base.sha', 'github.event.before',
                      'python3 scripts/check-changes.py --ci', 'needs.test.outputs.level',
                      'needs.test.outputs.assets', 'fetch-depth: 0'):
            self.assertIn(token, ci)
        self.assertNotIn('paths-ignore:', ci)


if __name__ == '__main__':
    unittest.main()
