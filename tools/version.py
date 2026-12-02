#!/usr/bin/env python3
"""KONTRA's version and its changelog, kept as one thing.

    tools/version.py current        0.6.30   (plugin/Cargo.toml)
    tools/version.py pending        3        changes since the version last changed
    tools/version.py cut            0.6.31   writes the version and its CHANGELOG section
    tools/version.py notes 0.6.31   that section as GitHub release notes

The version lives in `plugin/Cargo.toml`; the newest `## ` heading of
CHANGELOG.md names the same version (the plugin's About test fails
otherwise). `cut` writes both, plus Cargo.lock, in one change: the
monorepo's daily release job lands it as a pull request, and the public
mirror publishes a version once it has no `v` tag yet.

Versions are semver, 0.MINOR.PATCH while KONTRA is pre-1.0. Every release
raises PATCH. MINOR rises only for a major feature: a merged pull request
whose title is marked `!` (`feat!: ...`, `feat(ui)!: ...`).
"""
import argparse
import datetime as dt
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parent.parent
MANIFEST = ROOT / 'plugin' / 'Cargo.toml'
LOCK = ROOT / 'Cargo.lock'
CHANGELOG = ROOT / 'CHANGELOG.md'
REPO = 'https://github.com/DerpcatMusic/KONTRA'
VERSION_LINE = re.compile(r'^version = "(\d+)\.(\d+)\.(\d+)"$', re.M)


def git(*args):
    # Run from ROOT so `-- .` and `plugin/Cargo.toml` mean the same in the monorepo and the mirror.
    return subprocess.check_output(['git', *args], cwd=ROOT, text=True).strip()


def current():
    return '.'.join(VERSION_LINE.search(MANIFEST.read_text(encoding='utf-8')).groups())


def bump(version, subjects):
    """The version after `version`, given the titles merged since it."""
    major, minor, patch = map(int, version.split('.'))
    if any(re.match(r'\w+(\([^)]*\))?!:', s) for s in subjects):
        return f'{major}.{minor + 1}.0'
    return f'{major}.{minor}.{patch + 1}'


def changes():
    """(subject, body) of each first-parent commit touching KONTRA since its version last changed."""
    base = git('log', '-1', '--first-parent', '--format=%H', '-G', r'^version = "', '--', 'plugin/Cargo.toml')
    log = git('log', '--first-parent', '--format=%s%x1f%b%x1e', f'{base}..HEAD', '--', '.')
    parts = (c.partition('\x1f') for c in log.split('\x1e') if c.strip())
    return [(subject.strip(), body.strip()) for subject, _, body in parts]


def note(body):
    """A pull request's `Release note:` sentence, '' for none."""
    found = re.search(r'^Release note:[ \t]*(.*?)[ \t]*$', body or '', re.I | re.M)
    text = found.group(1).strip() if found else ''
    return '' if re.match(r'none\b', text, re.I) else text


def lines(entries):
    """CHANGELOG bullets: release notes first, then the other titles, one per pull request."""
    notes, titles, seen = [], [], set()
    for subject, body in entries:
        number = re.search(r'\(#(\d+)\)\s*$', subject)
        if number and number.group(1) in seen:
            continue  # ponytail: the mirror replays some merges twice; one line per PR number
        if number:
            seen.add(number.group(1))
        ref = f' (#{number.group(1)})' if number else ''
        if text := note(body):
            notes.append(f'- {text.rstrip(".")}{ref}')
        else:
            title = re.sub(r'^kontra(\([^)]*\))?:\s*', '', re.sub(r'\s*\(#\d+\)\s*$', '', subject))
            titles.append(f'- {title}{ref}')
    return notes + titles


def cut(today=None):
    """Raise the version and add its CHANGELOG section; '' when nothing changed."""
    entries = changes()
    if not entries:
        return ''
    old = current()
    new = bump(old, [s for s, _ in entries])
    MANIFEST.write_text(VERSION_LINE.sub(f'version = "{new}"', MANIFEST.read_text(encoding='utf-8'), count=1),
                        encoding='utf-8')
    lock = LOCK.read_text(encoding='utf-8')
    LOCK.write_text(lock.replace(f'name = "kontra-plugin"\nversion = "{old}"',
                                 f'name = "kontra-plugin"\nversion = "{new}"'), encoding='utf-8')
    date = today or dt.date.today().isoformat()
    section = '\n'.join([f'## {new} — {date}', '', *lines(entries), '', ''])
    text = CHANGELOG.read_text(encoding='utf-8')
    at = text.index('\n## ') + 1
    CHANGELOG.write_text(text[:at] + section + text[at:], encoding='utf-8')
    return new


def section(version, text=None):
    """CHANGELOG.md's section for `version` (its bullets) and the version before it."""
    text = text if text is not None else CHANGELOG.read_text(encoding='utf-8')
    parts = re.split(r'^## ', text, flags=re.M)[1:]
    for i, part in enumerate(parts):
        heading, _, body = part.partition('\n')
        if heading.split()[0] == version:
            previous = parts[i + 1].split()[0] if i + 1 < len(parts) else None
            return body.strip(), previous
    raise SystemExit(f'CHANGELOG.md has no section for {version}')


def notes(version):
    body, previous = section(version)
    out = [body, '', 'KONTRA is alpha software: expect rough edges, and '
           f'[tell us]({REPO}/issues/new/choose) what breaks.', '',
           '### Install', '',
           '- **Windows and Linux:** download the ZIP below, extract it and run the install script inside.',
           '- **macOS:** run the universal `.pkg` installer.', '',
           'KONTRA loads as a CLAP or VST3 plugin; rescan plugins in your DAW after installing.', '']
    if previous:
        out += [f'**Full changelog:** [v{previous}...v{version}]({REPO}/compare/v{previous}...v{version})', '']
    return '\n'.join(out)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('command', choices=['current', 'pending', 'cut', 'notes'])
    parser.add_argument('version', nargs='?')
    args = parser.parse_args()
    if args.command == 'notes':
        print(notes(args.version or current()))
    else:
        print({'current': current, 'pending': lambda: len(changes()), 'cut': cut}[args.command]())


if __name__ == '__main__':
    main()
