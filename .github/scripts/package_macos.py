#!/usr/bin/env python3
"""Compose same-revision arm64 and Intel plugin/app bundles into an installer payload."""
import argparse
import json
import plistlib
from pathlib import Path
import shutil
import subprocess

BUNDLES = {
    'clap': 'Library/Audio/Plug-Ins/CLAP/KONTRA.clap',
    'vst3': 'Library/Audio/Plug-Ins/VST3/KONTRA.vst3',
    'component': 'Library/Audio/Plug-Ins/Components/KONTRA.component',
    'app': 'Applications/KONTRA.app',
}


def app_info(version: str) -> dict:
    """Return Info.plist metadata for standalone KONTRA.app including CLAP/VST3 package UTTypes."""
    short_version = version.split('-', 1)[0]
    return {
        'CFBundleDevelopmentRegion': 'en',
        'CFBundleDisplayName': 'KONTRA',
        'CFBundleExecutable': 'KONTRA',
        'CFBundleIdentifier': 'com.derpcatmusic.kontra.standalone',
        'CFBundleInfoDictionaryVersion': '6.0',
        'CFBundleName': 'KONTRA',
        'CFBundlePackageType': 'APPL',
        'CFBundleShortVersionString': short_version,
        'CFBundleVersion': short_version,
        'KONTRAVersion': version,
        'LSMinimumSystemVersion': '11.0',
        'NSHighResolutionCapable': True,
        'NSMicrophoneUsageDescription': 'KONTRA uses audio input for live audio routing and sampling.',
        'UTImportedTypeDeclarations': [
            {
                'UTTypeIdentifier': 'org.free-audio.clap-plugin',
                'UTTypeDescription': 'CLAP Audio Plug-in',
                'UTTypeConformsTo': ['com.apple.package', 'com.apple.bundle'],
                'UTTypeTagSpecification': {
                    'public.filename-extension': ['clap'],
                },
            },
            {
                'UTTypeIdentifier': 'com.steinberg.vst3-plugin',
                'UTTypeDescription': 'VST3 Audio Plug-in',
                'UTTypeConformsTo': ['com.apple.package', 'com.apple.bundle'],
                'UTTypeTagSpecification': {
                    'public.filename-extension': ['vst3'],
                },
            },
        ],
        'CFBundleDocumentTypes': [
            {
                'CFBundleTypeName': 'CLAP Audio Plug-in',
                'CFBundleTypeRole': 'Viewer',
                'LSHandlerRank': 'Alternate',
                'LSTypeIsPackage': True,
                'LSItemContentTypes': ['org.free-audio.clap-plugin'],
                'CFBundleTypeExtensions': ['clap'],
            },
            {
                'CFBundleTypeName': 'VST3 Audio Plug-in',
                'CFBundleTypeRole': 'Viewer',
                'LSHandlerRank': 'Alternate',
                'LSTypeIsPackage': True,
                'LSItemContentTypes': ['com.steinberg.vst3-plugin'],
                'CFBundleTypeExtensions': ['vst3'],
            },
        ],
    }


def write_app_bundle(binary: Path, bundle: Path, version: str) -> None:
    """Assemble a single-architecture macOS KONTRA.app bundle from kontra-standalone."""
    if not binary.is_file():
        raise ValueError(f'Missing standalone binary: {binary}')
    if bundle.exists():
        shutil.rmtree(bundle)
    macos_dir = bundle / 'Contents/MacOS'
    macos_dir.mkdir(parents=True, exist_ok=True)
    exe = macos_dir / 'KONTRA'
    shutil.copy2(binary, exe)
    exe.chmod(0o755)
    plist = bundle / 'Contents/Info.plist'
    plist.write_bytes(plistlib.dumps(app_info(version), sort_keys=False))
    plist.chmod(0o644)


def compose(arm64, x86_64, stage, revision, version):
    if stage.exists():
        raise ValueError('Output stage already exists')
    for arch, root in [('arm64', arm64), ('x86_64', x86_64)]:
        if (root / 'SOURCE_COMMIT.txt').read_text().strip() != revision:
            raise ValueError(f'{arch}: source revision mismatch')
        for fmt in BUNDLES:
            binary = root / f'KONTRA.{fmt}/Contents/MacOS/KONTRA'
            actual = subprocess.check_output(['lipo', '-archs', str(binary)], text=True).split()
            if actual != [arch]:
                raise ValueError(f'{arch}/{fmt}: wrong architecture: {actual}')
    payload = stage / 'payload'
    for fmt, destination in BUNDLES.items():
        bundle = payload / destination
        shutil.copytree(arm64 / f'KONTRA.{fmt}', bundle)
        plist = bundle / 'Contents/Info.plist'
        info = plistlib.loads(plist.read_bytes())
        intel = plistlib.loads((x86_64 / f'KONTRA.{fmt}/Contents/Info.plist').read_bytes())
        for key in ('CFBundleExecutable', 'CFBundleIdentifier'):
            if intel.get(key) != info.get(key):
                raise ValueError(f'{fmt}: {key} differs between architectures')
        if info.get('CFBundleExecutable') != 'KONTRA' or not info.get('CFBundleIdentifier'):
            raise ValueError(f'{fmt}: invalid bundle identity')
        info['CFBundleVersion'] = info['CFBundleShortVersionString'] = version.split('-', 1)[0]
        info['KONTRAVersion'] = version
        plist.write_bytes(plistlib.dumps(info, sort_keys=False))
        binary = bundle / 'Contents/MacOS/KONTRA'
        subprocess.run(['lipo', '-create', str(arm64 / f'KONTRA.{fmt}/Contents/MacOS/KONTRA'),
                        str(x86_64 / f'KONTRA.{fmt}/Contents/MacOS/KONTRA'),
                        '-output', str(binary)], check=True)
        subprocess.run(['lipo', str(binary), '-verify_arch', 'arm64', 'x86_64'], check=True)
        binary.chmod(0o755)
    (stage / 'build-info.json').write_text(json.dumps(dict(version=version, revision=revision,
        target='universal-apple-darwin', architectures=['arm64', 'x86_64'], profile='release')) + '\n')
    for path in [payload, *payload.rglob('*')]:
        path.chmod(0o755 if path.is_dir() or path.name == 'KONTRA' else 0o644)


def main(argv=None) -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--write-app-bundle', type=Path, help='Assemble single-arch KONTRA.app at this path')
    parser.add_argument('--binary', type=Path, help='Path to kontra-standalone binary for --write-app-bundle')
    parser.add_argument('--arm64', type=Path)
    parser.add_argument('--x86-64', type=Path)
    parser.add_argument('--stage', type=Path)
    parser.add_argument('--revision')
    parser.add_argument('--version', required=True)
    args = parser.parse_args(argv)
    if args.write_app_bundle is not None:
        if args.binary is None:
            parser.error('--binary is required with --write-app-bundle')
        write_app_bundle(args.binary, args.write_app_bundle, args.version)
        return
    missing = [flag for flag, val in (
        ('--arm64', args.arm64),
        ('--x86-64', args.x86_64),
        ('--stage', args.stage),
        ('--revision', args.revision),
    ) if val is None]
    if missing:
        parser.error(f'missing required arguments: {", ".join(missing)}')
    compose(args.arm64, args.x86_64, args.stage, args.revision, args.version)


if __name__ == '__main__':
    main()
