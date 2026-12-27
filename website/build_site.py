#!/usr/bin/env python3
"""Build the public site from the checked-out revision, without private catalog caches."""
import argparse
import collections
from datetime import datetime
from html import escape
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys

SITE = Path(__file__).resolve().parent
ROOT = SITE.parent

REPO = 'https://github.com/DerpcatMusic/KONTRA'


def git(*args, cwd=ROOT):
    return subprocess.check_output(
        ['git', '-C', str(cwd), *args], text=True, stderr=subprocess.DEVNULL
    ).strip()


def current_revision(root=ROOT):
    for candidate in (root, ROOT):
        try:
            return git('rev-parse', 'HEAD', cwd=candidate)
        except (OSError, subprocess.CalledProcessError):
            continue
    return None


STATUSES = ('tested', 'done', 'partial', 'unseen', 'missing')
# Samplers with no reader yet: the roadmap's "next" list, in no promised order.
NEXT = ('Opus / EastWest', 'HALion', 'HISE', 'Other samplers')
ACTIVE_SAMPLERS = (
    (
        'Kontakt',
        'In development',
        'Loads .nki instruments, .nkm multis, .nkx/.nkc/.nkr containers, .ncw audio, and .nicnt library metadata. '
        'Renders instrument interfaces, runs KSP scripts, and models core effects and modulation.',
    ),
    (
        'UVI / Falcon',
        'In development',
        'Loads .ufs banks and .uvip programs with sample playback, scripting, and instrument interfaces in active development.',
    ),
)


def board_data(board):
    """The ROWS, AREAS and SUM arrays tools/parity-board.py embeds in its board script."""
    decoder, data = json.JSONDecoder(), {}
    for name in ('ROWS', 'AREAS', 'SUM'):
        start = re.search(rf'\b{name}=', board).end()
        data[name] = decoder.raw_decode(board, start)[0]
    return data


def load_board(root=ROOT):
    """Return the generated parity board HTML fragment when present, or None when absent."""
    parity_html = root / 'docs/PARITY.html'
    parity_script = root / 'tools/parity-board.py'
    if not parity_html.is_file() and parity_script.is_file() and (root / 'docs/parity').is_dir():
        subprocess.run([sys.executable, str(parity_script)], check=True)
    if not parity_html.is_file():
        return None
    match = re.search(r'<!-- board:start -->.*<!-- board:end -->', parity_html.read_text(), re.S)
    return match.group() if match else None


def meter(counts, small=False):
    """Cumulative stops for the segmented meter: tested, then done, then partial."""
    total, stops, run = sum(counts.values()) or 1, [], 0
    for status, var in zip(('tested', 'done', 'partial'), 'abc'):
        run += counts.get(status, 0)
        stops.append(f'--{var}:{100 * run / total:.1f}%')
    return f'<span class="meter{" small" if small else ""}" style="{";".join(stops)}" aria-hidden="true"></span>'


def render_samplers(data):
    """One rack strip per sampler: live meters for the ones KONTRA reads, the rest switched off."""
    areas = {}
    for row in data['ROWS']:
        areas.setdefault(row[1], collections.Counter())[row[4]] += 1
    summary = {label: counts for label, counts, _ in data['SUM']}
    strips = ''
    for sampler in dict.fromkeys(f for _, _, f in data['AREAS']):
        counts, dl = collections.Counter(), ''
        for area, title, owner in data['AREAS']:
            if owner != sampler:
                continue
            c = areas.get(area, collections.Counter())
            counts += c
            n = sum(c.values())
            dl += f'<div><dt>{escape(title)}</dt><dd>{c["tested"] + c["done"]:,} of {n:,} done</dd>{meter(c, True)}</div>'
        total, passing = sum(counts.values()), counts['tested'] + counts['done']
        plays, playable, clean = '', summary.get(f'{sampler} corpus (playable)'), summary.get(f'{sampler} corpus (clean: 0 audible/script drops)')
        if playable:
            plays = f'<p class="corpus">Plays <b>{playable[1] + playable[2]:,} of {playable[0]:,}</b> instruments in the test collection'
            plays += f', {clean[1] + clean[2]:,} of them with nothing dropped.</p>' if clean else '.</p>'
        name = 'UVI / Falcon' if sampler == 'UVI' else sampler
        strips += (f'<li class="strip is-active"><div class="strip-head"><span class="power" aria-hidden="true"></span><h3>{escape(name)}</h3><span class="stage">In development</span></div>'
                   f'<div class="strip-body"><p class="headline"><strong>{100 * passing / (total or 1):.0f}%</strong><span>{passing:,} of {total:,} features done, {counts["partial"]:,} partly</span></p>{meter(counts)}'
                   f'<dl class="areas">{dl}</dl>{plays}</div></li>')
    for name in NEXT:
        strips += f'<li class="strip is-next"><div class="strip-head"><span class="power" aria-hidden="true"></span><h3>{name}</h3><span class="stage">Next</span></div></li>'
    key = ''.join(f'<li style="--c:var(--{s})">{t}</li>' for s, t in (('tested', 'Done and tested'), ('done', 'Done'), ('partial', 'Partly done'), ('off', 'Not yet')))
    return f'<ul class="key" aria-label="Meter colours">{key}</ul><ol class="rack">{strips}</ol>'


def render_samplers_fallback():
    """Fallback rack strips when no generated parity board is present."""
    strips = ''
    for name, stage, summary in ACTIVE_SAMPLERS:
        strips += (
            f'<li class="strip is-active"><div class="strip-head"><span class="power" aria-hidden="true"></span>'
            f'<h3>{escape(name)}</h3><span class="stage">{escape(stage)}</span></div>'
            f'<div class="strip-body"><p>{escape(summary)}</p></div></li>'
        )
    for name in NEXT:
        strips += f'<li class="strip is-next"><div class="strip-head"><span class="power" aria-hidden="true"></span><h3>{escape(name)}</h3><span class="stage">Next</span></div></li>'
    return f'<ol class="rack">{strips}</ol>'


def render_board_fallback():
    """Honest format-support overview rendered when the generated board is absent."""
    return (
        '<div class="note">'
        '<p>KONTRA is alpha software under active daily development. Current builds support '
        '<strong>Kontakt</strong> (<code>.nki</code>, <code>.nkm</code>, <code>.nkx</code>, '
        '<code>.nkc</code>, <code>.nkr</code>, <code>.ncw</code>, <code>.nicnt</code>), '
        '<strong>UVI / Falcon</strong> (<code>.ufs</code>, <code>.uvip</code>), and native '
        '<code>.kontra</code> presets across CLAP, VST3, Audio Unit on macOS, and standalone builds.</p>'
        f'<p>Follow daily changes on <a href="{REPO}/releases">GitHub Releases</a>, check open library reports on '
        f'<a href="{REPO}/issues">GitHub Issues</a>, or <a href="{REPO}/issues/new/choose">report a problem</a> '
        'with a specific library.</p>'
        '</div>'
    )


def render_sound(sound):
    """The sound scoreboard: the same notes played in Kontakt and in KONTRA, per library."""
    libraries = sound['libraries']
    passed, total = sum(l['passed'] for l in libraries), sum(l['total'] for l in libraries)
    measured = datetime.fromisoformat(sound['measured']).strftime('%d %b %Y').lstrip('0')
    revision = sound.get('revision')
    at = f' at <a href="{REPO}/commit/{escape(revision, quote=True)}">{escape(revision[:7])}</a>' if revision else ''
    rows = ''
    for l in libraries:
        name = escape(l['name'])
        misses = ''.join(f'<li>{escape(m)}</li>' for m in l['misses'])
        rows += (f'<div class="score-row"><h3>{name}</h3>{meter({"tested": l["passed"], "off": l["total"] - l["passed"]})}'
                 f'<span>{l["passed"]} of {l["total"]}</span>')
        if misses:
            rows += f'<details><summary>What differs</summary><ul>{misses}</ul></details>'
        rows += '</div>'
    return f'''<section class="block" aria-labelledby="sound"><h2 id="sound">Sound against Kontakt</h2>
<p>Each library plays the same 13 things in Kontakt and in KONTRA: single notes low, middle and high at three strengths, a chord, fast repeats, a mod wheel sweep and a pedalled phrase. A play matches when loudness, tone in every third-octave band, start time, attack, release and left/right balance are all within about 1 dB and 5 ms. Measured {measured}{at}.</p>
<p class="total"><strong>{passed} of {total}</strong> plays match.</p><div class="scores">{rows}</div></section>'''


def build(output, root=ROOT):
    output = output.resolve()
    root = Path(root).resolve()
    if output == SITE or SITE.is_relative_to(output):
        raise ValueError('Build into a separate output directory, not the source tree')
    output.mkdir(parents=True, exist_ok=True)
    shutil.copytree(SITE / 'assets', output / 'assets', dirs_exist_ok=True)
    for pattern in ('*.html', '*.css', '*.js'):
        for source in SITE.glob(pattern):
            shutil.copy2(source, output / source.name)
    # Progress is the one roadmap and compatibility page. When the generated parity board is
    # present (or can be generated locally), embed it; otherwise render the honest fallback view.
    board = load_board(root)
    revision = current_revision(root)
    page = (SITE / 'progress.html').read_text()
    if board is not None:
        samplers_markup = render_samplers(board_data(board))
        board_markup = (
            '<p>Each Kontakt and UVI feature KONTRA supports or is working toward, with its status, '
            f'the test that proves it and the change that brought it.</p>\n{board}'
        )
    else:
        samplers_markup = render_samplers_fallback()
        board_markup = render_board_fallback()
    revision_markup = (
        f'Generated from <a href="{REPO}/commit/{revision}">{revision[:7]}</a>.'
        if revision
        else f'Source on <a href="{REPO}">GitHub</a>.'
    )
    parts = {
        'revision': revision_markup,
        'samplers': samplers_markup,
        'sound': render_sound(json.loads((SITE / 'progress.json').read_text())['sound']),
        'board': board_markup,
    }
    for name, markup in parts.items():
        marker = f'<!-- progress:{name} -->'
        assert page.count(marker) == 1, f'Progress template marker {name} missing or duplicated'
        page = page.replace(marker, markup)
    (output / 'progress.html').write_text(page)
    # Old addresses: the compatibility table and the roadmap are both on Progress now.
    for old, anchor in (('features.html', '#features'), ('parity.html', '#features'), ('tracker/index.html', '#features'), ('roadmap.html', '#samplers')):
        (output / old).parent.mkdir(exist_ok=True)
        to = '../' * old.count('/') + 'progress.html' + anchor
        (output / old).write_text(f'<!doctype html><html lang="en"><meta charset="utf-8"><meta http-equiv="refresh" content="0;url={to}"><title>Progress — KONTRA</title><a href="{to}">Progress</a></html>')
    rev_label = revision[:7] if revision else 'unknown'
    print(f'Built the site at {rev_label} into {output}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('output', type=Path)
    parser.add_argument('--root', type=Path, default=ROOT, help='Repository root containing optional docs/PARITY.html')
    args = parser.parse_args()
    build(args.output, root=args.root)
