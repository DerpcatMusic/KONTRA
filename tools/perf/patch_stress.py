"""Run serial, isolated 48 kHz patch renders. Emit one JSON record per case.

Build kontra-host's release render example, then run
python3 tools/perf/patch_stress.py /path/to/render file.nki bank.ufs/preset.uvip
"""
import argparse
from array import array
import hashlib
import itertools
from collections import Counter
import json
import math
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile


def schedule(pattern):
    if pattern == "screen":
        phrase = schedule("dense")["KONTRA_PHRASE"].split(",")[:64]
        return {"KONTRA_PHRASE": ",".join(phrase), "KONTRA_HOLD": "0.34", "KONTRA_TAIL": "0.12"}
    if pattern == "chords":
        return {"KONTRA_CHORDS": "1"}
    if pattern == "single":
        return {}
    if pattern == "bend":
        return {
            "KONTRA_PHRASE": ",".join(f"{k}:0:1.5" for k in (48, 52, 55, 64, 67, 71, 72)),
            "KONTRA_CC": "1=100,11=127,pb:8193@0.4,pb:16383@0.8,pb:0@1,pb:8192@1.2",
        }
    # 16 distinct attacks every 80 ms. Three overlapping groups of keys
    # keep note-offs unambiguous, with release tails on top of 48 held notes.
    notes = []
    for group in range(24):
        for offset in range(16):
            key = 36 + 3 * offset + group % 3
            if key >= 60:
                key += 1  # reserve middle C for the renderer's primary note
            notes.append(f"{key}:{group * 0.08:.2f}:0.23")
    return {"KONTRA_PHRASE": ",".join(notes), "KONTRA_HOLD": "2.1"}


def summarize(log, frames):
    header, sep, data = log.partition("callback_us block events voices ")
    if not sep:
        raise ValueError("renderer did not emit callback timings")
    columns, *lines = data.splitlines()
    stages = columns.split() + ["unattributed_us"]
    rows = []
    for line in lines:
        if line.startswith("callbacks "):
            break
        values = list(map(float, line.split()))
        if len(values) != len(stages) + 3 or not all(map(math.isfinite, values)):
            raise ValueError("invalid timing row")
        rows.append(values + [max(0, values[0] - sum(values[4:]))])
    if not rows:
        raise ValueError("empty render")
    rows.sort(key=lambda r: r[0])
    worst = rows[-1]
    tail = rows[-math.ceil(len(rows) / 100):]
    costs = {name: round(sum(row[i] for row in tail) / len(tail), 2)
             for i, name in enumerate(stages, 4)}
    stats = re.search(r"^peak (\S+), Stats \{ (.*) \}", header, re.M)
    if not stats or not math.isfinite(float(stats[1])):
        raise ValueError("missing render statistics")
    counts = dict(re.findall(r"(\w+): (\d+)", stats[2]))
    result = {
        "callbacks": len(rows),
        "over_budget": sum(row[0] > frames * 1e6 / 48000 for row in rows),
        "max_voices": int(max(r[3] for r in rows)),
        "peak": float(stats[1]), "silent_or_below_print_precision": float(stats[1]) == 0,
        **{k: int(counts[k]) for k in ("missing_frames", "voices_stolen", "voices_cut",
                                        "notes_refused", "events_refused", "actions_unhandled")},
        **{f"p{p}_us": rows[math.ceil(p * len(rows) / 100) - 1][0] for p in (50, 95, 99, 99.9)},
        "max_us": worst[0], "worst_block": int(worst[1]), "worst_events": int(worst[2]),
        "worst_voices": int(worst[3]), "tail_leader": max(costs, key=costs.get),
        "slowest_one_percent_mean_us": costs,
    }
    # Events here are external inputs. Deferred script work can also run
    # in a block without input, so preserve all measured stage totals.
    for label, has_input in (("input_blocks", True), ("other_blocks", False)):
        subset = [r for r in rows if (r[2] > 0) == has_input]
        result[label] = {
            "count": len(subset),
            "over_budget": sum(r[0] > frames * 1e6 / 48000 for r in subset),
            "total_ms": round(sum(r[0] for r in subset) / 1000, 3),
            "stages_ms": {name.removesuffix("_us"): round(sum(r[i] for r in subset) / 1000, 3)
                          for i, name in enumerate(stages, 4)},
        }
    loaded = re.search(r"^(.+): (\d+) zones, loaded in ", header, re.M)
    if loaded:
        result["loaded_name"] = loaded[1]
        result["loaded_zones"] = int(loaded[2])
        result["import_diagnostics"] = dict(Counter(re.findall(
            r"^  ((?:Broken|Audible|Latent|Cosmetic) [^:\n]+):", header, re.M)))
        purged = re.search(r"^purged: (\d+) groups,", header, re.M)
        if purged:
            result["purged_groups"] = int(purged[1])
    # VM, zone and Lua timers overlap the outer stage buckets. Always use
    # the same slow callbacks, never add these to the outer totals.
    detail_header, detail_sep, detail_rows = header.partition("detail block ")
    if detail_sep:
        labels, *samples = detail_rows.splitlines()
        names = labels.split()
        details = {}
        for line in samples:
            if not line.startswith("detail "):
                continue
            _, index, *fields = line.split()
            values = tuple(map(float, fields))
            if len(values) != len(names) or not all(map(math.isfinite, values)):
                raise ValueError("invalid detail row")
            details[int(index)] = values
        if len(details) != len(rows) or details.keys() != {int(row[1]) for row in rows}:
            raise ValueError("incomplete callback details")
        result["inclusive_tail_mean_us"] = {
            name: round(sum(details[int(row[1])][i] for row in tail) / len(tail), 2)
            for i, name in enumerate(names) if name.endswith("_us")
        }
        result["inclusive_total_ms"] = {
            name: round(sum(record[i] for record in details.values()) / 1000, 3)
            for i, name in enumerate(names) if name.endswith("_us")
        }
        result["failed_read_frames"] = {
            name: int(sum(record[i] for record in details.values()))
            for i, name in enumerate(names) if not name.endswith("_us")
        }
        stream = re.search(r"^stream StreamStats \{ (.*) \}", detail_header, re.M)
        if stream:
            result["stream"] = {k: int(v) for k, v in re.findall(r"(\w+): (\d+)", stream[1])}
    return result


def check_audio(data, expected_frames):
    # The render example writes a 44-byte WAV header and interleaved stereo f32.
    if data[:4] != b"RIFF" or data[36:40] != b"data" or len(data) != 44 + 8 * expected_frames:
        raise ValueError("unexpected render length or WAV format")
    samples = array("f")
    samples.frombytes(data[44:])
    if sys.byteorder != "little":
        samples.byteswap()
    if not all(map(math.isfinite, samples)):
        raise ValueError("non-finite rendered samples")
    return hashlib.sha256(data).hexdigest()


def measure(renderer, path, wav, env, frames, timeout):
    wav.unlink(missing_ok=True)
    run = subprocess.run([renderer.resolve(), path, "60", wav], env=env,
                         capture_output=True, text=True, errors="replace", timeout=timeout)
    if run.returncode:
        raise ValueError(f"exit {run.returncode} {run.stderr[-500:]}")
    result = summarize(run.stdout, frames)
    result["wav_sha256"] = check_audio(wav.read_bytes(), result["callbacks"] * frames)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("renderer", type=Path)
    parser.add_argument("patches", nargs="+")
    parser.add_argument("--baseline", type=Path, help="compare with another instrumented renderer")
    parser.add_argument("--detail", action="store_true", help="time VM, zone and allocation work and classify failed reads")
    parser.add_argument("--blocks", nargs="+", type=int, choices=[32, 64, 128, 256, 512],
                        default=[64, 256])
    patterns = ["single", "bend", "chords", "dense"]
    parser.add_argument("--patterns", nargs="+", choices=patterns + ["screen"], default=patterns,
                        help="screen uses the first four dense attacks for a short library sweep")
    parser.add_argument("--timeout", type=float, default=120)
    parser.add_argument("--repeat", type=int, default=1, help="alternate baseline order across paired runs")
    args = parser.parse_args()
    if args.repeat < 1:
        parser.error("--repeat must be positive")
    failed = False
    with tempfile.TemporaryDirectory() as tmp:
        wav = Path(tmp) / "render.wav"
        for path in args.patches:
            for frames in args.blocks:
                for pattern, run in itertools.product(args.patterns, range(args.repeat)):
                    result = dict(patch=path, frames=frames, pattern=pattern, run=run + 1)
                    env = {k: v for k, v in os.environ.items() if not k.startswith("KONTRA_")}
                    env.update(KONTRA_BLOCK=str(frames), KONTRA_PROFILE="1", **schedule(pattern))
                    if args.detail:
                        env["KONTRA_DETAIL"] = "1"
                    try:
                        case = (path, wav, env, frames, args.timeout)
                        if args.baseline and run % 2 == 0:
                            result["baseline"] = measure(args.baseline, *case)
                        result.update(measure(args.renderer, *case))
                        if args.baseline and run % 2 == 1:
                            result["baseline"] = measure(args.baseline, *case)
                        if args.baseline:
                            before = result["baseline"]
                            result["wav_equal"] = before["wav_sha256"] == result["wav_sha256"]
                            result["overrun_delta"] = result["over_budget"] - before["over_budget"]
                            failed |= not result["wav_equal"]
                    except (OSError, ValueError, KeyError, subprocess.TimeoutExpired) as error:
                        failed = True
                        result["error"] = str(error)
                    print(json.dumps(result, allow_nan=False), flush=True)
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
