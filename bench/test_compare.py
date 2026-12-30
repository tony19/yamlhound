import pathlib
import stat
import subprocess
import sys
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).with_name('compare.py')


def fake(root, name, body):
    path = root / name
    path.write_text(f'#!{sys.executable}\n{body}\n')
    path.chmod(path.stat().st_mode | stat.S_IXUSR)
    return str(path)


class CompareTest(unittest.TestCase):
    def run_pair(self, base, head):
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            return subprocess.run(
                [sys.executable, str(SCRIPT), '--rounds', '4',
                 '--base', fake(root, 'base', base), '--head', fake(root, 'head', head)],
                capture_output=True, text=True)

    def test_slower_build_fails(self):
        done = self.run_pair('pass', 'sum(range(8_000_000))')
        self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
        self.assertIn('Slower', done.stdout)

    def test_faster_build_passes(self):
        done = self.run_pair('sum(range(8_000_000))', 'pass')
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)

    def test_missing_linter_is_skipped(self):
        done = self.run_pair('raise SystemExit(70)', 'raise SystemExit(70)')
        self.assertEqual(done.returncode, 0)
        self.assertIn('Skipped', done.stdout)

    def test_newly_broken_build_fails(self):
        self.assertEqual(self.run_pair('pass', 'raise SystemExit(70)').returncode, 1)


if __name__ == '__main__':
    unittest.main()
