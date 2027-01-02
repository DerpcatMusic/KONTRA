import importlib.util
from pathlib import Path
import subprocess
import sys
import unittest

VERSION_PY = Path(__file__).resolve().parents[1] / 'version.py'
spec = importlib.util.spec_from_file_location('release_version', VERSION_PY)
version = importlib.util.module_from_spec(spec)
spec.loader.exec_module(version)


class VersionTest(unittest.TestCase):
    def test_every_release_raises_patch_and_a_marked_major_feature_raises_minor(self):
        self.assertEqual(version.bump('0.4.4', ['fix(ui): menus scroll (#1)']), '0.4.5')
        self.assertEqual(version.bump('0.4.4', ['fix: a (#1)', 'feat(kontakt): snapshots (#2)']), '0.4.5')
        self.assertEqual(version.bump('0.5.9', ['feat!: new state format (#3)']), '0.6.0')
        self.assertEqual(version.bump('0.5.9', ['feat(ui)!: a new editor (#5)']), '0.6.0')
        self.assertEqual(version.bump('0.5.9', ['feature flags tidied (#4)']), '0.5.10')

    def test_notes_lead_and_each_pull_request_is_one_line(self):
        entries = [('kontra: faster scans (#7)', ''),
                   ('kontra: faster scans (#7)', ''),
                   ('mui: tokens (#8)', 'Release note: none (internal)'),
                   ('kontra(ui): knobs (#9)', 'Release note: Knobs turn smoothly.')]
        self.assertEqual(version.lines(entries),
                         ['- Knobs turn smoothly (#9)', '- faster scans (#7)', '- mui: tokens (#8)'])

    def test_the_section_and_the_version_before_it(self):
        text = '# Changelog\n\nintro\n\n## 0.6.31 — 2026-12-01\n\n- a (#1)\n\n## 0.6.30 — 2026-11-29\n\n- b\n'
        self.assertEqual(version.section('0.6.31', text), ('- a (#1)', '0.6.30'))
        self.assertEqual(version.section('0.6.30', text), ('- b', None))

    def test_the_manifest_and_the_newest_changelog_heading_agree(self):
        newest = version.section(version.current())  # exits when CHANGELOG.md lacks the version
        self.assertTrue(newest[0])
        heading = version.CHANGELOG.read_text(encoding='utf-8').split('\n## ', 1)[1].split()[0]
        self.assertEqual(heading, version.current())

    def test_current_and_notes_cli_commands_remain_active(self):
        cur = subprocess.run([sys.executable, str(VERSION_PY), 'current'], capture_output=True, text=True, check=False)
        self.assertEqual(cur.returncode, 0, cur.stderr)
        self.assertEqual(cur.stdout.strip(), version.current())

        notes_res = subprocess.run(
            [sys.executable, str(VERSION_PY), 'notes', cur.stdout.strip()],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(notes_res.returncode, 0, notes_res.stderr)
        self.assertIn('### Install', notes_res.stdout)

    def test_cut_is_retired_and_points_to_matari_release_cut_kontra(self):
        with self.assertRaises(SystemExit) as ctx:
            version.cut()
        self.assertIn('matari release cut kontra', str(ctx.exception))
        self.assertIn('python3 tools/matari.py release cut kontra', str(ctx.exception))

        res = subprocess.run([sys.executable, str(VERSION_PY), 'cut'], capture_output=True, text=True, check=False)
        self.assertNotEqual(res.returncode, 0)
        self.assertIn('matari release cut kontra', res.stderr)
        self.assertIn('python3 tools/matari.py release cut kontra', res.stderr)
        self.assertIn('.changes/kontra/*.toml', res.stderr)

    def test_format_notes_body_groups_and_strips_prefixes_without_dropping_items(self):
        flat = (
            '- fix: Fix Kontakt tempo sync.\n'
            '- optimization: Cut audio-thread CPU load by 36%.\n'
            '- feat: Add macro strip.\n'
            '- improvement: Tighten mixer spacing.\n'
        )
        self.assertEqual(
            version.format_notes_body(flat),
            '### Features\n'
            '- Add macro strip.\n'
            '\n'
            '### Performance\n'
            '- Cut audio-thread CPU load by 36%.\n'
            '\n'
            '### Improvements\n'
            '- Tighten mixer spacing.\n'
            '\n'
            '### Fixes\n'
            '- Fix Kontakt tempo sync.',
        )

        grouped = (
            '> Major speed, parity, and UI release.\n\n'
            '### Performance\n'
            '- optimization: Faster voice resampling.\n\n'
            '### Fixes\n'
            '- fix: Preserve live compressor controls.\n'
        )
        self.assertEqual(
            version.format_notes_body(grouped),
            '> Major speed, parity, and UI release.\n'
            '\n'
            '### Performance\n'
            '- Faster voice resampling.\n'
            '\n'
            '### Fixes\n'
            '- Preserve live compressor controls.',
        )


if __name__ == '__main__':
    unittest.main()
