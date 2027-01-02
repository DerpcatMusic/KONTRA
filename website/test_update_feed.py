"""Exercise the release and Pages handoff with disposable signing material."""
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
import zipfile

import update_feed as feed


class UpdateFeed(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.folder = Path(tmp.name)
        self.site = self.folder / "site"
        self.version = "1.6.2"
        self.latest = self.site / "updates/latest.json"
        for platform, name in feed.ASSETS.items():
            (self.folder / (feed.MAC_PACKAGE if platform == "macos" else name)).write_bytes(platform.encode())
        self.private = feed.openssl("genpkey", "-algorithm", "Ed25519").decode()
        self.public = subprocess.check_output(
            ["openssl", "pkey", "-pubout", "-outform", "DER"], input=self.private.encode()
        )[-32:].hex()

    def test_signed_release_is_self_contained(self):
        feed.publish(self.version, self.folder, self.public, self.private)
        fetched = self.folder / "downloaded"
        fetched.mkdir()
        for name in (feed.MANIFEST, feed.MAC_PACKAGE, feed.ASSETS["linux"], feed.ASSETS["windows"]):
            shutil.copyfile(self.folder / name, fetched / name)
        feed.stage(self.version, fetched, self.site, "00" * 32 + "," + self.public)
        meta = json.loads(self.latest.read_text())
        self.assertEqual(meta["url"], "https://github.com/DerpcatMusic/KONTRA/releases/tag/v1.6.2")
        self.assertEqual(meta["download_base"], "https://derpcatmusic.github.io/KONTRA/updates/")
        self.assertNotIn("matari", self.latest.read_text().lower())
        self.assertEqual(meta["record"].splitlines()[:3],
                         ["moose-update-1", "bundle KONTRA", "version 1.6.2"])
        for line in meta["record"].splitlines()[3:]:
            platform, _, size, key = line.split()
            data = (self.latest.parent / key).read_bytes()
            if platform == "macos":
                with zipfile.ZipFile(self.latest.parent / key) as archive:
                    self.assertEqual(archive.namelist(), [feed.MAC_PACKAGE])
                    self.assertEqual(archive.read(feed.MAC_PACKAGE), b"macos")
            else:
                self.assertEqual(data, platform.encode())
            self.assertEqual(int(size), len(data))

    def test_unsigned_and_legacy_releases_only_link_to_the_tag(self):
        for existing in (False, True):
            if existing:
                feed.publish(self.version, self.folder, "", "")
            feed.stage(self.version, self.folder, self.site, "")
            self.assertEqual(json.loads(self.latest.read_text()), feed.release(self.version))
            self.assertEqual(list(self.latest.parent.iterdir()), [self.latest])

    def test_wrong_tag_damaged_zip_or_wrong_public_key_stops_deployment(self):
        feed.publish(self.version, self.folder, self.public, self.private)
        with self.assertRaises(ValueError):
            feed.stage("1.6.3", self.folder, self.site, self.public)
        with self.assertRaises(ValueError):
            feed.stage(self.version, self.folder, self.site, "00" * 32)
        (self.folder / feed.ASSETS["linux"]).write_bytes(b"wrong")
        with self.assertRaises(ValueError):
            feed.stage(self.version, self.folder, self.site, self.public)
        self.assertFalse(self.latest.exists())

    def test_incomplete_configuration_does_not_silently_downgrade(self):
        for public, private in [(self.public, ""), ("", self.private)]:
            with self.assertRaises(ValueError):
                feed.publish(self.version, self.folder, public, private)
        self.assertFalse((self.folder / feed.MANIFEST).exists())


if __name__ == "__main__":
    unittest.main()
