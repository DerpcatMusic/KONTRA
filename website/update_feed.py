"""Publish the personal edition's stable release using the Moose update format."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import zipfile

REPO = "https://github.com/DerpcatMusic/KONTRA"
BASE = "https://derpcatmusic.github.io/KONTRA/updates/"
MAC_PACKAGE = "KONTRA-macos-universal.pkg"
ASSETS = {
    "linux": "KONTRA-linux-x86_64.zip",
    "macos": "KONTRA-macos-universal.zip",
    "windows": "KONTRA-windows-x86_64.zip",
}
MANIFEST = "KONTRA-update.json"


def release(version: str) -> dict[str, str]:
    if not re.fullmatch(r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)", version):
        raise ValueError("Expected a stable release version")
    return {"name": "KONTRA", "version": version, "url": f"{REPO}/releases/tag/v{version}"}


def record(version: str, folder: Path) -> str:
    # macOS elevation expects a signed PKG at the ZIP root. Fixed metadata
    # makes the validated PKG produce the same bytes at publish and deploy.
    package = folder / MAC_PACKAGE
    if not package.stat().st_size:
        raise ValueError("Empty macOS package")
    with zipfile.ZipFile(folder / ASSETS["macos"], "w") as archive:
        with package.open("rb") as src, archive.open(zipfile.ZipInfo(MAC_PACKAGE), "w") as dst:
            shutil.copyfileobj(src, dst)
    lines = ["moose-update-1", "bundle KONTRA", f"version {version}"]
    for platform, name in ASSETS.items():
        asset = folder / name
        size = asset.stat().st_size
        if not size:
            raise ValueError(f"Empty archive: {name}")
        digest = hashlib.sha256()
        with asset.open("rb") as stream:
            for block in iter(lambda: stream.read(1024 * 1024), b""):
                digest.update(block)
        lines.append(f"{platform} {digest.hexdigest()} {size} v{version}/{name}")
    return "\n".join(lines) + "\n"


def openssl(*args: str) -> bytes:
    return subprocess.check_output(["openssl", *args], stdin=subprocess.DEVNULL, stderr=subprocess.PIPE)


def verify(message: str, signature: bytes, public: str) -> None:
    keys = [key.strip() for key in public.split(",")]
    if not all(re.fullmatch("[0-9a-f]{64}", key) for key in keys):
        raise ValueError("Expected comma-separated lowercase hex Ed25519 public keys")
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "record").write_bytes(message.encode())
        (root / "signature").write_bytes(signature)
        for key in keys:
            # RFC 8410 SubjectPublicKeyInfo for a raw Ed25519 key.
            (root / "pub.der").write_bytes(bytes.fromhex("302a300506032b6570032100" + key))
            try:
                openssl("pkeyutl", "-verify", "-rawin", "-pubin", "-keyform", "DER",
                        "-inkey", str(root / "pub.der"), "-in", str(root / "record"),
                        "-sigfile", str(root / "signature"))
                return
            except subprocess.CalledProcessError:
                continue
        raise ValueError("No trusted KONTRA key verified this release")


def publish(version: str, folder: Path, public: str, private: str) -> None:
    feed = release(version)
    if public or private:
        if not (private and public):
            raise ValueError("Configure both KONTRA update keys or neither")
        message = record(version, folder)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "private.pem").write_text(private.strip() + "\n")
            (root / "record").write_bytes(message.encode())
            sig = openssl("pkeyutl", "-sign", "-rawin", "-inkey", str(root / "private.pem"),
                          "-in", str(root / "record"))
        verify(message, sig, public)
        feed.update(record=message, signature=sig.hex(), download_base=BASE)
    else:
        print("::warning::No personal update key configured. Offering manual download only.")
    (folder / MANIFEST).write_text(json.dumps(feed) + "\n", encoding="utf-8")


def stage(version: str, folder: Path, site: Path, public: str) -> None:
    # Derive all addresses and file names locally. Never follow links in release metadata.
    feed = release(version)
    out = site / "updates"
    source = folder / MANIFEST
    meta = json.loads(source.read_text(encoding="utf-8")) if source.exists() else {}
    if meta and any(meta.get(k) != v for k, v in feed.items()):
        raise ValueError("Release tag or product mismatch")
    if "signature" in meta:
        message = record(version, folder)
        if meta.get("record") != message or meta.get("download_base") != BASE:
            raise ValueError("Update archives do not match the release record")
        verify(message, bytes.fromhex(meta["signature"]), public)
        dest = out / f"v{version}"
        dest.mkdir(parents=True, exist_ok=True)
        for name in ASSETS.values():
            shutil.copyfile(folder / name, dest / name)
        feed.update(record=message, signature=meta["signature"], download_base=BASE)
    out.mkdir(parents=True, exist_ok=True)
    (out / "latest.json").write_text(json.dumps(feed) + "\n", encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version")
    parser.add_argument("folder", type=Path)
    parser.add_argument("--site", type=Path)
    args = parser.parse_args()
    key = os.environ.get("KONTRA_UPDATE_PUBLIC_KEY", "").strip()
    if args.site:
        stage(args.version, args.folder, args.site, key)
    else:
        publish(args.version, args.folder, key, os.environ.pop("KONTRA_UPDATE_SIGNING_KEY", ""))
