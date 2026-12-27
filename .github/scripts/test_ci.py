"""Offline tests for change filtering, stable gate and snapshot dependencies."""
import glob
import itertools
import os
from pathlib import Path
import re
import subprocess
import tempfile
import textwrap
import tomllib
import unittest

from ci_changes import build_relevant, changed_code

ROOT = Path(__file__).resolve().parents[2]


class Changes(unittest.TestCase):
    def test_paths(self):
        for path in ("README.md", "docs/CI.md", "audits/report.json"):
            self.assertFalse(build_relevant(path), path)
        for path in ("src/access.rs", "tests/playback.rs", "Cargo.toml", "Cargo.lock",
                     "build.rs", ".cargo/config.toml", "vendor/new/file.rs", "assets/font.ttf",
                     ".github/workflows/ci.yml", "rust-toolchain.toml", "new-input.dat",
                     "THIRD_PARTY.md", "LICENSE", "NOTICE", "docs/LEGAL.md",
                     "licenses/MOOSE/NOTICE", "licenses/THIRD_PARTY_NOTICES.txt"):
            self.assertTrue(build_relevant(path), path)

    def test_git_diffs_fail_closed(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            def git(*args):
                return subprocess.check_output(["git", *args], cwd=root, stderr=subprocess.DEVNULL).decode().strip()
            git("init", "-q", "-b", "ci-test")
            git("config", "user.email", "ci@example.invalid")
            git("config", "user.name", "CI test")
            (root / "README.md").write_text("one")
            git("add", ".")
            git("commit", "-qm", "base")
            base = git("rev-parse", "HEAD")
            (root / "README.md").write_text("two")
            git("commit", "-qam", "docs")
            self.assertFalse(changed_code(base, "HEAD", cwd=root))
            self.assertFalse(changed_code("HEAD", "HEAD", cwd=root))
            self.assertTrue(changed_code(base, "HEAD", force=True, cwd=root))
            self.assertTrue(changed_code("missing-tag", "HEAD", cwd=root))
            self.assertTrue(changed_code("", "HEAD", cwd=root))
            self.assertTrue(changed_code("0" * 40, "HEAD", cwd=root))
            git("mv", "README.md", "source.rs")
            git("commit", "-qm", "renamed into source")
            self.assertTrue(changed_code(base, "HEAD", cwd=root))
            before_delete = git("rev-parse", "HEAD")
            git("rm", "source.rs")
            git("commit", "-qm", "remove source")
            self.assertTrue(changed_code(before_delete, "HEAD", cwd=root))


class Gates(unittest.TestCase):
    def test_required_gate_fails_closed(self):
        workflow = (ROOT / ".github/workflows/ci.yml").read_text()
        gate = textwrap.dedent(workflow.split("      - name: Require all checks\n", 1)[1].split("        run: |\n", 1)[1])
        for checks, v3 in itertools.product(("success", "failure", "cancelled", "skipped"), repeat=2):
            env = dict(os.environ, CHECKS=checks, V3=v3)
            result = subprocess.run(["bash", "-e", "-c", gate], env=env)
            self.assertEqual(result.returncode == 0, checks == v3 == "success")

    def test_v3_verify_covers_every_workspace_and_format_vendor_crate(self):
        ws_toml = tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]
        excludes = set(ws_toml.get("exclude", []))
        expected = {"ni-file", "ncw", "uvi-file"}
        for pattern in ws_toml["members"]:
            for rel in glob.glob(str(ROOT / pattern)):
                rel_path = Path(rel).relative_to(ROOT).as_posix()
                if rel_path in excludes:
                    continue
                manifest = Path(rel) / "Cargo.toml"
                if manifest.is_file():
                    data = tomllib.loads(manifest.read_text())
                    if "package" in data:
                        expected.add(data["package"]["name"])

        v3_verify = (ROOT / ".github/workflows/v3-verify.yml").read_text()
        covered = {
            pkg
            for matrix_line in re.findall(r'crates:\s*"([^"]+)"', v3_verify)
            for pkg in re.findall(r"-p\s+([A-Za-z0-9_-]+)", matrix_line)
        }
        self.assertEqual(expected - covered, set())
        self.assertIn("--manifest-path vendor/ni-file/Cargo.toml -p ni-file", v3_verify)

    def test_release_uses_v3_verification(self):
        release = (ROOT / ".github/workflows/release.yml").read_text()
        # Triggered when plugin/Cargo.toml version changes on main, and on demand.
        self.assertIn("on:\n  push:\n    branches: [main]\n    paths: [plugin/Cargo.toml]", release)
        self.assertIn("  workflow_dispatch:", release)
        self.assertNotIn("gh release delete", release)
        self.assertIn("uses: ./.github/workflows/v3-verify.yml", release)
        self.assertIn("needs.check.outputs.released == 'false'", release)
        freeze = release.split("  freeze-release:\n", 1)[1].split("  validate-pc:\n", 1)[0]
        self.assertIn("    needs: [bundle, macos-universal, licenses]", freeze)
        publish = release.split("  publish:\n", 1)[1]
        self.assertIn("    needs: [verify, freeze-release, validate-pc, validate-macos]", publish)
        self.assertIn("artifact-ids:", publish)
        self.assertNotIn("pattern: release-", publish)
        self.assertIn("cargo moose build --clap --vst3 -p kontra-plugin", release)
        self.assertIn("--write-app-bundle \"target/bundles/${{ matrix.target }}/KONTRA.app\"", release)
        self.assertIn('"$bundles/KONTRA.app"', release)
        self.assertIn("compatibility/KONTRA.app", release)
        self.assertIn("/Applications/KONTRA.app", release)
        self.assertIn("gh release create", release)

        release_meta = tomllib.loads((ROOT / "release.toml").read_text())["release"]
        self.assertEqual(release_meta["macos_formats"], ["CLAP", "VST3", "AU", "Standalone"])

        ci = (ROOT / ".github/workflows/ci.yml").read_text()
        self.assertIn("uses: ./.github/workflows/v3-verify.yml", ci)
        self.assertNotIn("sampler-", ci)
        self.assertNotIn("kontakto", ci)


if __name__ == "__main__":
    unittest.main()
