#!/usr/bin/env python3
"""Commercial Corpus AST Harvester for Kontakt (.nki/.nkm/.ksp) and UVI (.ufs/.lua/.uvip).

Scans commercial libraries or pre-extracted directories to emit `docs/parity/corpus-usage.json`,
ranking every KSP command, built-in var, callback, `$ENGINE_PAR_*`, `$CONTROL_PAR_*`,
`$EVENT_PAR_*`, `$ZONE_PAR_*`, `$LOOP_PAR_*`, and every UVI Lua symbol + XML tag/attribute
by exact library/bank, patch/program, and call-site frequency.

Public-mirror safe:
- Corpus paths come ONLY from CLI flags (`--kontakt-dir`, `--uvi-dir`) or env vars
  (`KONTRA_KONTAKT_CORPUS_DIR`, `KONTRA_UVI_CORPUS_DIR`).
- Never embeds local filesystem paths or proprietary script text in `corpus-usage.json`.
- Gracefully skips any format whose corpus directory is unset or missing.
"""

from __future__ import annotations

import argparse
import collections
import concurrent.futures
import hashlib
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
from typing import Any

if __package__ in (None, ""):
    sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent.parent))
    from parity_ledger import rust_scan, toml_io
else:
    from . import rust_scan, toml_io

KONTRA_ROOT = pathlib.Path(__file__).resolve().parent.parent.parent

# Fast regexes applied ONLY AFTER comment stripping.
_KSP_CALL_RE = re.compile(r"\b([a-z_][a-z0-9_]*)\s*\(", re.I)
_KSP_CB_RE = re.compile(r"^\s*on\s+([a-z_][a-z0-9_]*)\b", re.I | re.M)
_KSP_SIGIL_RE = re.compile(r"([$%~@!][A-Za-z_][A-Za-z0-9_]*)")

_LUA_CALL_RE = re.compile(r"(?<![.:])\b([A-Za-z_][A-Za-z0-9_]*)\s*(?:\(|\{)")
_LUA_METHOD_RE = re.compile(r"[:.]\s*([A-Za-z_][A-Za-z0-9_]*)\s*\(")
_LUA_CB_DEF_RE = re.compile(r"\bfunction\s+(on[A-Z][A-Za-z0-9_]*)\s*\(")
_LUA_SET_PARAM_RE = re.compile(r':\s*(?:set|get)Parameter\s*\(\s*["\']([A-Za-z_][A-Za-z0-9_]*)["\']')

# Fast streaming XML open-tag scanner (avoids DOM blowup on 19 MB AO .uvip files)
_XML_TAG_RE = re.compile(r"<([A-Za-z_][A-Za-z0-9_:-]*)([^>]*?)/?>", re.S)
_XML_ATTR_RE = re.compile(r"\b([A-Za-z_][A-Za-z0-9_:-]*)\s*=")


class _UsageAccum:
    def __init__(self) -> None:
        self.calls: dict[str, int] = collections.Counter()
        self.patches: dict[str, set[str]] = collections.defaultdict(set)
        self.libs: dict[str, set[str]] = collections.defaultdict(set)

    def add(self, sym: str, count: int, lib_id: str, patch_id: str) -> None:
        if count <= 0:
            return
        self.calls[sym] += count
        self.patches[sym].add(patch_id)
        self.libs[sym].add(lib_id)

    def to_ranked_list(self) -> list[dict[str, Any]]:
        rows = [
            {
                "symbol": sym,
                "libraries": len(self.libs[sym]),
                "patches": len(self.patches[sym]),
                "calls": cnt,
            }
            for sym, cnt in self.calls.items()
        ]
        rows.sort(key=lambda r: (-r["libraries"], -r["patches"], -r["calls"], r["symbol"]))
        return rows


def _count_ksp_symbols(text: str, abi_sets: dict[str, set[str]]) -> dict[str, dict[str, int]]:
    """Parse comment-stripped KSP source into per-category symbol call counts (cacheable by SHA-256)."""
    clean = rust_scan.strip_ksp_comments(text)
    counts: dict[str, dict[str, int]] = {k: {} for k in abi_sets}

    for cb, cnt in collections.Counter(m.group(1).lower() for m in _KSP_CB_RE.finditer(clean)).items():
        if cb in abi_sets["callbacks"]:
            counts["callbacks"][cb] = cnt

    for cmd, cnt in collections.Counter(m.group(1).lower() for m in _KSP_CALL_RE.finditer(clean)).items():
        if cmd in abi_sets["commands"]:
            counts["commands"][cmd] = cnt

    for raw_sym, cnt in collections.Counter(m.group(1) for m in _KSP_SIGIL_RE.finditer(clean)).items():
        up = raw_sym.upper()
        bare = up.lstrip("$%~@!")
        if bare in abi_sets["engine_pars"]:
            counts["engine_pars"][f"${bare}"] = counts["engine_pars"].get(f"${bare}", 0) + cnt
        elif bare in abi_sets["control_pars"]:
            counts["control_pars"][f"${bare}"] = counts["control_pars"].get(f"${bare}", 0) + cnt
        elif bare in abi_sets["event_pars"]:
            counts["event_pars"][f"${bare}"] = counts["event_pars"].get(f"${bare}", 0) + cnt
        elif bare in abi_sets["zone_pars"]:
            counts["zone_pars"][f"${bare}"] = counts["zone_pars"].get(f"${bare}", 0) + cnt
        elif bare in abi_sets["loop_pars"]:
            counts["loop_pars"][f"${bare}"] = counts["loop_pars"].get(f"${bare}", 0) + cnt
        elif up in abi_sets["vars"]:
            counts["vars"][up] = counts["vars"].get(up, 0) + cnt
    return counts


def harvest_ksp_text(
    text: str,
    lib_id: str,
    patch_id: str,
    abi_sets: dict[str, set[str]],
    accums: dict[str, _UsageAccum],
    cache: dict[str, dict[str, dict[str, int]]] | None = None,
) -> None:
    """Harvest comment-stripped KSP source into per-category usage accumulators (with SHA-256 dedup cache)."""
    if cache is not None:
        digest = hashlib.sha256(text.encode("utf-8", errors="ignore")).hexdigest()
        counts = cache.get(digest)
        if counts is None:
            counts = _count_ksp_symbols(text, abi_sets)
            cache[digest] = counts
    else:
        counts = _count_ksp_symbols(text, abi_sets)
    for cat, sym_map in counts.items():
        acc = accums[cat]
        for sym, cnt in sym_map.items():
            acc.add(sym, cnt, lib_id, patch_id)


def harvest_uvi_lua_text(
    text: str,
    bank_id: str,
    script_id: str,
    abi_sets: dict[str, set[str]],
    accums: dict[str, _UsageAccum],
) -> None:
    """Harvest comment-stripped UVI Lua source into per-category usage accumulators."""
    clean = rust_scan.strip_lua_comments(text)

    for cb, cnt in collections.Counter(m.group(1) for m in _LUA_CB_DEF_RE.finditer(clean)).items():
        if cb in abi_sets["lua_callbacks"]:
            accums["lua_callbacks"].add(cb, cnt, bank_id, script_id)

    for fn, cnt in collections.Counter(m.group(1) for m in _LUA_CALL_RE.finditer(clean)).items():
        if fn in abi_sets["lua_globals"]:
            accums["lua_globals"].add(fn, cnt, bank_id, script_id)

    for mem, cnt in collections.Counter(m.group(1) for m in _LUA_METHOD_RE.finditer(clean)).items():
        if mem in abi_sets["lua_members"]:
            accums["lua_members"].add(mem, cnt, bank_id, script_id)

    for pname, cnt in collections.Counter(m.group(1) for m in _LUA_SET_PARAM_RE.finditer(clean)).items():
        accums["lua_param_names"].add(pname, cnt, bank_id, script_id)


def harvest_uvi_xml_text(
    text: str,
    bank_id: str,
    program_id: str,
    abi_elements: set[str],
    accums: dict[str, _UsageAccum],
) -> None:
    """Harvest UVI `.uvip` XML tags and `(Tag.Attr)` pairs in streaming single-pass fashion."""
    tag_counts: dict[str, int] = collections.Counter()
    attr_counts: dict[str, int] = collections.Counter()
    for m in _XML_TAG_RE.finditer(text):
        tag = m.group(1)
        if tag in abi_elements:
            tag_counts[tag] += 1
            body = m.group(2)
            if body:
                for am in _XML_ATTR_RE.finditer(body):
                    attr = am.group(1)
                    attr_counts[f"{tag}.{attr}"] += 1
    for tag, cnt in tag_counts.items():
        accums["xml_elements"].add(tag, cnt, bank_id, program_id)
    for pair, cnt in attr_counts.items():
        accums["xml_attrs"].add(pair, cnt, bank_id, program_id)


def _cargo_target_dir(manifest_dir: pathlib.Path) -> pathlib.Path | None:
    if env_dir := os.environ.get("CARGO_TARGET_DIR"):
        return pathlib.Path(env_dir)
    try:
        r = subprocess.run(
            ["cargo", "metadata", "--no-deps", "--format-version", "1"],
            cwd=str(manifest_dir),
            capture_output=True,
            text=True,
            timeout=10,
        )
        if r.returncode == 0:
            return pathlib.Path(json.loads(r.stdout)["target_directory"])
    except Exception:
        return None
    return None


def _find_example_bin(repo_root: pathlib.Path, name: str) -> pathlib.Path | None:
    roots = [repo_root / "target", repo_root / "vendor/uvi-file/target"]
    for mdir in (repo_root, repo_root / "vendor/uvi-file"):
        td = _cargo_target_dir(mdir)
        if td and td not in roots:
            roots.append(td)
    for base in roots:
        for profile in ("release", "debug"):
            cand = base / profile / "examples" / name
            if cand.is_file() and os.access(cand, os.X_OK):
                return cand
    return None


def _extract_kontakt_nki(bin_path: pathlib.Path, nki: pathlib.Path, out_dir: pathlib.Path) -> list[pathlib.Path]:
    res = subprocess.run(
        [str(bin_path), str(nki), str(out_dir)],
        capture_output=True,
        text=True,
        timeout=60,
    )
    if res.returncode != 0:
        return []
    return sorted(out_dir.glob("*.ksp"))


def harvest_kontakt_corpus(
    kontakt_dir: pathlib.Path,
    kontakt_abi: dict[str, Any],
    scripts_bin: pathlib.Path | None = None,
    max_patches_per_lib: int = 0,
    workers: int = 4,
) -> dict[str, Any]:
    abi_sets = {
        "commands": {c["name"].lower() for c in kontakt_abi.get("commands", [])},
        "vars": {v["name"].upper() for v in kontakt_abi.get("vars", [])},
        "callbacks": {c["name"].lower() for c in kontakt_abi.get("callbacks", [])},
        "engine_pars": {p["bare"].upper() for p in kontakt_abi.get("engine_pars", [])},
        "control_pars": {p["bare"].upper() for p in kontakt_abi.get("control_pars", [])},
        "event_pars": {p["bare"].upper() for p in kontakt_abi.get("event_pars", [])},
        "zone_pars": {p["bare"].upper() for p in kontakt_abi.get("zone_pars", [])},
        "loop_pars": {p["bare"].upper() for p in kontakt_abi.get("loop_pars", [])},
    }
    accums = {k: _UsageAccum() for k in abi_sets}

    if not kontakt_dir.is_dir():
        return {"scanned": False, "reason": "directory not found"}

    # Collect raw `.ksp` files directly (unit tests or pre-extracted directories)
    raw_ksps = sorted(kontakt_dir.rglob("*.ksp"))
    nki_files = sorted(list(kontakt_dir.rglob("*.nki")) + list(kontakt_dir.rglob("*.nkm")))

    libraries_seen: set[str] = set()
    patches_scanned = 0
    scripts_scanned = 0
    total_lines = 0
    errors = 0

    ksp_cache: dict[str, dict[str, dict[str, int]]] = {}
    if raw_ksps:
        for ksp in raw_ksps:
            rel = ksp.relative_to(kontakt_dir)
            lib_id = rel.parts[0] if len(rel.parts) > 1 else "root"
            patch_id = rel.as_posix()
            libraries_seen.add(lib_id)
            txt = ksp.read_text(encoding="utf-8", errors="ignore")
            total_lines += txt.count("\n") + 1
            scripts_scanned += 1
            patches_scanned += 1
            harvest_ksp_text(txt, lib_id, patch_id, abi_sets, accums, cache=ksp_cache)
    elif nki_files and scripts_bin:
        by_lib: dict[str, list[pathlib.Path]] = collections.defaultdict(list)
        for p in nki_files:
            rel = p.relative_to(kontakt_dir)
            lib_id = rel.parts[0] if len(rel.parts) > 1 else "root"
            by_lib[lib_id].append(p)

        selected: list[tuple[str, pathlib.Path]] = []
        for lib_id, plist in sorted(by_lib.items()):
            libraries_seen.add(lib_id)
            if max_patches_per_lib > 0 and len(plist) > max_patches_per_lib:
                step = max(1, len(plist) // max_patches_per_lib)
                plist = plist[::step][:max_patches_per_lib]
            for p in plist:
                selected.append((lib_id, p))

        with tempfile.TemporaryDirectory(prefix="kontra_ksp_harvest_") as td:
            td_path = pathlib.Path(td)

            def _job(idx_item: tuple[int, tuple[str, pathlib.Path]]) -> tuple[str, str, list[str], bool]:
                idx, (lib_id, nki) = idx_item
                sub = td_path / f"p_{idx}"
                sub.mkdir(parents=True, exist_ok=True)
                ksps = _extract_kontakt_nki(scripts_bin, nki, sub)
                texts = [k.read_text(encoding="utf-8", errors="ignore") for k in ksps]
                patch_id = f"{lib_id}::patch_{idx:04d}"
                return lib_id, patch_id, texts, (len(ksps) == 0)

            with concurrent.futures.ThreadPoolExecutor(max_workers=max(1, workers)) as ex:
                for lib_id, patch_id, texts, empty in ex.map(_job, enumerate(selected)):
                    patches_scanned += 1
                    if empty:
                        errors += 1
                        continue
                    for txt in texts:
                        total_lines += txt.count("\n") + 1
                        scripts_scanned += 1
                        harvest_ksp_text(txt, lib_id, patch_id, abi_sets, accums, cache=ksp_cache)
    else:
        return {
            "scanned": False,
            "reason": "no .ksp files found and scripts extractor binary unavailable",
        }

    return {
        "scanned": True,
        "summary": {
            "libraries": len(libraries_seen),
            "patches_scanned": patches_scanned,
            "scripts_scanned": scripts_scanned,
            "script_lines": total_lines,
            "patches_without_scripts": errors,
        },
        "usage": {k: v.to_ranked_list() for k, v in accums.items()},
    }


def harvest_uvi_corpus(
    uvi_dir: pathlib.Path,
    uvi_abi: dict[str, Any],
    dump_bin: pathlib.Path | None = None,
    xml_bin: pathlib.Path | None = None,
    xml_stride_large_bank: int = 5,
    large_bank_threshold: int = 100,
) -> dict[str, Any]:
    abi_sets = {
        "lua_callbacks": {c["name"] for c in uvi_abi.get("lua_callbacks", [])},
        "lua_globals": {g["name"] for g in uvi_abi.get("lua_globals", [])},
        "lua_members": {m for c in uvi_abi.get("lua_classes", []) for m in c.get("members", [])},
    }
    abi_elements = {e["name"] for e in uvi_abi.get("xml_elements", [])}

    accums = {
        "lua_callbacks": _UsageAccum(),
        "lua_globals": _UsageAccum(),
        "lua_members": _UsageAccum(),
        "lua_param_names": _UsageAccum(),
        "xml_elements": _UsageAccum(),
        "xml_attrs": _UsageAccum(),
    }

    if not uvi_dir.is_dir():
        return {"scanned": False, "reason": "directory not found"}

    raw_luas = sorted(uvi_dir.rglob("*.lua"))
    raw_uvips = sorted(uvi_dir.rglob("*.uvip"))
    ufs_files = sorted(uvi_dir.rglob("*.ufs"))

    banks_seen: set[str] = set()
    scripts_scanned = 0
    programs_scanned = 0
    programs_total = 0
    lua_lines = 0

    if raw_luas or raw_uvips:
        for lf in raw_luas:
            rel = lf.relative_to(uvi_dir)
            bank_id = rel.parts[0] if len(rel.parts) > 1 else "root"
            banks_seen.add(bank_id)
            txt = lf.read_text(encoding="utf-8", errors="ignore")
            lua_lines += txt.count("\n") + 1
            scripts_scanned += 1
            harvest_uvi_lua_text(txt, bank_id, rel.as_posix(), abi_sets, accums)
        for xf in raw_uvips:
            rel = xf.relative_to(uvi_dir)
            bank_id = rel.parts[0] if len(rel.parts) > 1 else "root"
            banks_seen.add(bank_id)
            txt = xf.read_text(encoding="utf-8", errors="ignore")
            programs_total += 1
            programs_scanned += 1
            harvest_uvi_xml_text(txt, bank_id, rel.as_posix(), abi_elements, accums)
    elif ufs_files and (dump_bin or xml_bin):
        for bidx, ufs in enumerate(ufs_files):
            bank_id = f"bank_{bidx:03d}"
            banks_seen.add(bank_id)
            if dump_bin:
                with tempfile.TemporaryDirectory(prefix="kontra_uvi_lua_") as td:
                    td_path = pathlib.Path(td)
                    res = subprocess.run(
                        [str(dump_bin), str(ufs), ".lua", str(td_path)],
                        capture_output=True,
                        text=True,
                        timeout=120,
                    )
                    if res.returncode == 0:
                        for sidx, lf in enumerate(sorted(td_path.glob("*.lua"))):
                            txt = lf.read_text(encoding="utf-8", errors="ignore")
                            lua_lines += txt.count("\n") + 1
                            scripts_scanned += 1
                            harvest_uvi_lua_text(txt, bank_id, f"{bank_id}::lua_{sidx:04d}", abi_sets, accums)
            if xml_bin:
                with tempfile.TemporaryDirectory(prefix="kontra_uvi_xml_") as td:
                    td_path = pathlib.Path(td)
                    res = subprocess.run(
                        [str(xml_bin), str(ufs), str(td_path)],
                        capture_output=True,
                        text=True,
                        timeout=300,
                    )
                    if res.returncode == 0:
                        uvips = sorted(td_path.glob("*.uvip"))
                        programs_total += len(uvips)
                        stride = xml_stride_large_bank if len(uvips) > large_bank_threshold else 1
                        for pidx, xf in enumerate(uvips[::stride]):
                            txt = xf.read_text(encoding="utf-8", errors="ignore")
                            programs_scanned += 1
                            harvest_uvi_xml_text(txt, bank_id, f"{bank_id}::prog_{pidx:04d}", abi_elements, accums)
    else:
        return {
            "scanned": False,
            "reason": "no .lua/.uvip files found and UFS extractor binaries unavailable",
        }

    return {
        "scanned": True,
        "summary": {
            "banks": len(banks_seen),
            "lua_scripts_scanned": scripts_scanned,
            "lua_lines": lua_lines,
            "programs_total": programs_total,
            "programs_xml_scanned": programs_scanned,
        },
        "usage": {k: v.to_ranked_list() for k, v in accums.items()},
    }



_MULTI_FORMAT_EXTS: dict[str, tuple[str, ...]] = {
    "toontrack": (".sd3p", ".ezdp", ".ttpreset"),
    "ample": (".acpf", ".ascf"),
    "sfz": (".sfz",),
    "sf2": (".sf2",),
    "decentsampler": (".dspreset", ".dslibrary"),
    "hydrogen": (".h2drumkit", "drumkit.xml"),
    "native": (".kontra",),
}


def harvest_generic_format_corpus(fmt: str, fmt_dir: pathlib.Path) -> dict[str, Any]:
    """Harvest patch/library counts for non-Kontakt/non-UVI sampler format directories."""
    if not fmt_dir.is_dir():
        return {"scanned": False, "reason": "directory not found"}
    exts = _MULTI_FORMAT_EXTS.get(fmt, ())
    acc = _UsageAccum()
    libs: set[str] = set()
    patches = 0
    for p in sorted(fmt_dir.rglob("*")):
        if not p.is_file():
            continue
        low = p.name.lower()
        if any(low.endswith(ext) for ext in exts):
            rel = p.relative_to(fmt_dir)
            lib_id = rel.parts[0] if len(rel.parts) > 1 else "root"
            libs.add(lib_id)
            patches += 1
            acc.add(p.suffix.lower() or p.name.lower(), 1, lib_id, rel.as_posix())
    if patches == 0:
        return {"scanned": False, "reason": f"no {fmt} instruments found"}
    return {
        "scanned": True,
        "summary": {"libraries": len(libs), "patches_scanned": patches},
        "usage": {"format": acc.to_ranked_list()},
    }


def harvest_all(
    repo_root: pathlib.Path = KONTRA_ROOT,
    kontakt_dir: pathlib.Path | None = None,
    uvi_dir: pathlib.Path | None = None,
    extra_format_dirs: dict[str, pathlib.Path] | None = None,
    out_path: pathlib.Path | None = None,
    kontakt_scripts_bin: pathlib.Path | None = None,
    uvi_dump_bin: pathlib.Path | None = None,
    uvi_xml_bin: pathlib.Path | None = None,
    max_patches_per_lib: int = 0,
    workers: int = 4,
) -> dict[str, Any]:
    k_abi = toml_io.load_toml(repo_root / "docs/parity/kontakt_abi.toml")
    u_abi = toml_io.load_toml(repo_root / "docs/parity/uvi_abi.toml")

    k_bin = kontakt_scripts_bin or _find_example_bin(repo_root, "scripts")
    # Distinguish kontakt scripts bin vs uvi scripts bin by inspecting package or explicit path
    d_bin = uvi_dump_bin or _find_example_bin(repo_root, "dump_member")
    x_bin = uvi_xml_bin or _find_example_bin(repo_root, "program_xml")

    kontakt_res = (
        harvest_kontakt_corpus(
            kontakt_dir,
            k_abi,
            scripts_bin=k_bin,
            max_patches_per_lib=max_patches_per_lib,
            workers=workers,
        )
        if kontakt_dir
        else {"scanned": False, "reason": "no --kontakt-dir / KONTRA_KONTAKT_CORPUS_DIR supplied"}
    )

    uvi_res = (
        harvest_uvi_corpus(
            uvi_dir,
            u_abi,
            dump_bin=d_bin,
            xml_bin=x_bin,
        )
        if uvi_dir
        else {"scanned": False, "reason": "no --uvi-dir / KONTRA_UVI_CORPUS_DIR supplied"}
    )

    payload: dict[str, Any] = {
        "schema_version": 1,
        "kontakt": kontakt_res,
        "uvi": uvi_res,
    }
    for fmt, fdir in sorted((extra_format_dirs or {}).items()):
        payload[fmt] = harvest_generic_format_corpus(fmt, fdir)
    target = out_path or (repo_root / "docs/parity/corpus-usage.json")
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(json.dumps(payload, indent=2, sort_keys=False) + "\n", encoding="utf-8")
    return payload


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="Harvest commercial Kontakt & UVI corpus AST symbol frequencies.")
    ap.add_argument("--kontakt-dir", default=os.environ.get("KONTRA_KONTAKT_CORPUS_DIR", ""))
    ap.add_argument("--uvi-dir", default=os.environ.get("KONTRA_UVI_CORPUS_DIR", ""))
    ap.add_argument("--out", default="")
    ap.add_argument("--kontakt-scripts-bin", default="")
    ap.add_argument("--uvi-dump-bin", default="")
    ap.add_argument("--uvi-xml-bin", default="")
    ap.add_argument("--max-patches-per-lib", type=int, default=0)
    ap.add_argument("--workers", type=int, default=4)
    args = ap.parse_args(argv)

    payload = harvest_all(
        kontakt_dir=pathlib.Path(args.kontakt_dir) if args.kontakt_dir else None,
        uvi_dir=pathlib.Path(args.uvi_dir) if args.uvi_dir else None,
        out_path=pathlib.Path(args.out) if args.out else None,
        kontakt_scripts_bin=pathlib.Path(args.kontakt_scripts_bin) if args.kontakt_scripts_bin else None,
        uvi_dump_bin=pathlib.Path(args.uvi_dump_bin) if args.uvi_dump_bin else None,
        uvi_xml_bin=pathlib.Path(args.uvi_xml_bin) if args.uvi_xml_bin else None,
        max_patches_per_lib=args.max_patches_per_lib,
        workers=args.workers,
    )
    print("Kontakt:", payload["kontakt"].get("summary", payload["kontakt"].get("reason")))
    print("UVI:", payload["uvi"].get("summary", payload["uvi"].get("reason")))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
