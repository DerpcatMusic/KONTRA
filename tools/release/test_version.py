import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('release_version', Path(__file__).resolve().parents[1] / 'version.py')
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


if __name__ == '__main__':
    unittest.main()
