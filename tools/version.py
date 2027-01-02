#!/usr/bin/env python3
"""KONTRA's version and release-notes helper.

    tools/version.py current        1.2.1   (plugin/Cargo.toml)
    tools/version.py pending        3       changes since the version last changed
    tools/version.py notes 1.2.1    that section as GitHub release notes
    tools/version.py cut            (retired; use `matari release cut kontra`)

The version lives in `plugin/Cargo.toml`; the newest `## ` heading of
CHANGELOG.md names the same version (the plugin's About test fails
otherwise). Releases are cut from the monorepo root with
`python3 tools/matari.py release cut kontra`, consuming `.changes/kontra/*.toml`
fragments so public `CHANGELOG.md` and `CHANGELOG.internal.md` stay cleanly
separated. `current` and `notes` remain active for the public mirror's
release workflow.
"""
import argparse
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


RETIRED_CUT_MESSAGE = (
    "error: `tools/version.py cut` is retired and disabled.\n"
    "Cut KONTRA releases from the monorepo root with `matari release cut kontra`:\n"
    "    python3 tools/matari.py release cut kontra\n"
    "This consumes `.changes/kontra/*.toml` fragments so public `CHANGELOG.md` and\n"
    "`CHANGELOG.internal.md` stay cleanly separated."
)


def cut(today=None):
    """Retired: fail loudly and point callers to `matari release cut kontra`."""
    raise SystemExit(RETIRED_CUT_MESSAGE)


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


CATEGORY_HEADINGS = (
    ('feat', 'Features'),
    ('optimization', 'Performance'),
    ('improvement', 'Improvements'),
    ('fix', 'Fixes'),
)
CATEGORY_PREFIX = re.compile(r'^(feat|optimization|improvement|fix):\s+', re.I)


def _strip_prefix(item):
    return CATEGORY_PREFIX.sub('', item.strip(), count=1)


def format_notes_body(body):
    """Format a CHANGELOG section as concise, grouped release notes without dropping any bullet."""
    lines = [ln.rstrip() for ln in body.splitlines()]
    has_subheadings = any(ln.lstrip().startswith('### ') for ln in lines)
    if has_subheadings:
        out = []
        for raw in lines:
            stripped = raw.strip()
            if not stripped:
                continue
            if stripped.startswith('#'):
                if out and out[-1] != '':
                    out.append('')
                out.append(stripped)
            elif stripped.startswith('>'):
                out.append(stripped)
                out.append('')
            elif stripped.startswith(('- ', '* ')):
                out.append(f'- {_strip_prefix(stripped[2:])}')
            else:
                out.append(stripped)
        return '\n'.join(out).strip()

    lead_ins = []
    grouped = {cat: [] for cat, _ in CATEGORY_HEADINGS}
    other = []
    for raw in lines:
        stripped = raw.strip()
        if not stripped:
            continue
        if stripped.startswith('>'):
            lead_ins.append(stripped)
            continue
        item = stripped[2:].strip() if stripped.startswith(('- ', '* ')) else stripped
        m = CATEGORY_PREFIX.match(item)
        if m:
            grouped[m.group(1).lower()].append(item[m.end():].strip())
        else:
            other.append(item)

    active = [(title, grouped[cat]) for cat, title in CATEGORY_HEADINGS if grouped[cat]]
    out = []
    if lead_ins:
        out.extend(lead_ins)
        out.append('')
    total_categorized = sum(len(items) for _, items in active)
    if len(active) >= 2 or (len(active) == 1 and total_categorized >= 2):
        for title, items in active:
            if out and out[-1] != '':
                out.append('')
            out.append(f'### {title}')
            out.extend(f'- {item}' for item in items)
        if other:
            if out and out[-1] != '':
                out.append('')
            out.append('### Other')
            out.extend(f'- {item}' for item in other)
    else:
        for _, items in active:
            out.extend(f'- {item}' for item in items)
        out.extend(f'- {item}' for item in other)
    return '\n'.join(out).strip()


def notes(version):
    body, previous = section(version)
    formatted = format_notes_body(body)
    out = [formatted, '', 'KONTRA is alpha software: expect rough edges, and '
           f'[tell us]({REPO}/issues/new/choose) what breaks.', '',
           '### Install', '',
           '- **In-app updates:** open **Settings** or **About -> Updates** for signed one-click updates.',
           '- **Windows and Linux:** download the ZIP below, extract it, and run the install script inside.',
           '- **macOS:** run the signed universal `.pkg` installer (or copy from the ZIP).', '',
           'KONTRA loads as a CLAP, VST3, AU (macOS), or Standalone app; rescan plugins in your DAW after installing.', '']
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
