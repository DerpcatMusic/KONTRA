#!/usr/bin/env python3
"""Single-Source Binary ABI Extractor for Kontakt 8.13 and UVI Workstation 4.0.9.

Generates:
  - docs/parity/kontakt_abi.toml
  - docs/parity/uvi_abi.toml

Public-mirror safe: NEVER requires private absolute paths. Pass RE cache directories via
`--kontakt-re-dir` / `--uvi-re-dir` or env vars `KONTRA_KONTAKT_RE_DIR` / `KONTRA_UVI_RE_DIR`.
When RE caches are absent, falls back gracefully to checked-in repo snapshots and preserves
previously extracted RE metadata from existing ABI TOML files.
"""

from __future__ import annotations

import argparse
import collections
import os
import pathlib
import re
import sys
from typing import Any

if __package__ in (None, ""):
    sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent.parent))
    from parity_ledger import rust_scan, toml_io
else:
    from . import rust_scan, toml_io

KONTRA_ROOT = pathlib.Path(__file__).resolve().parent.parent.parent

# 2 Kontakt 8 declaration keywords beyond builtins.rs
# (`get_num_menu_items`, `max`, `min` are NOT valid Kontakt 8.13 KSP builtins —
# verified `compiled: false` in `tools/ksp-conformance/golden.json`)
_EXTRA_KSP_COMMANDS = ("instpers", "pers")

# 5 Kontakt 8.13 built-in system variables beyond builtins.rs
_EXTRA_KSP_VARS = (
    "$INST_PERFVIEW_ID",
    "$NI_ASYNC_STR_VALUE",
    "$NI_DB3_DATABASE_DIR",
    "$NI_ROOT_PANEL",
    "$NI_SQLITE_PATH",
)

# 16 canonical Kontakt KSP callbacks (excluding the combined manual heading `on rpn/nrpn`)
_CANONICAL_KSP_CALLBACKS = (
    "async_complete",
    "controller",
    "init",
    "listener",
    "midi_in",
    "note",
    "note_controller",
    "nrpn",
    "persistence_changed",
    "pgs_changed",
    "poly_at",
    "release",
    "rpn",
    "ui_control",
    "ui_controls",
    "ui_update",
)

# RE-observed UVI callbacks & globals beyond lua.uvi.net official reference
_UVI_RE_CALLBACKS = ("onLoadIntoSlot", "onNoteDepressed")
_UVI_RE_GLOBALS = ("removeLayerFromActiveIds", "setVoiceParameter")


def _read_tsv(path: pathlib.Path) -> list[dict[str, str]]:
    if not path.is_file():
        return []
    lines = [
        l.rstrip("\n").split("\t")
        for l in path.read_text(encoding="utf-8", errors="ignore").splitlines()
        if l and not l.startswith("#")
    ]
    if not lines:
        return []
    hdr = lines[0]
    return [dict(zip(hdr, row)) for row in lines[1:]]


def _key_of(name: str) -> str:
    return re.sub(r"[^a-z0-9]", "", name.lower().replace("(legacy)", ""))


def _scan_kontakt_re_strings(re_dir: pathlib.Path | None) -> set[str]:
    """Scan Kontakt 8.13 strings.tsv for KSP `$ENGINE_PAR_*` / `ENGINE_PAR_*` and symbol strings."""
    if not re_dir or not (re_dir / "strings.tsv").is_file():
        return set()
    found: set[str] = set()
    tok_re = re.compile(
        r"\b((?:ENGINE|CONTROL|EVENT|ZONE|LOOP)_PAR_[A-Z0-9_]+|NI_[A-Z0-9_]+|INST_PERFVIEW_ID)\b"
    )
    with (re_dir / "strings.tsv").open("r", encoding="utf-8", errors="ignore") as f:
        for line in f:
            if "_PAR_" in line or "NI_" in line or "INST_PERFVIEW_ID" in line:
                for m in tok_re.finditer(line):
                    found.add(m.group(1))
    return found


def extract_kontakt_abi(
    repo_root: pathlib.Path = KONTRA_ROOT,
    kontakt_re_dir: pathlib.Path | None = None,
) -> dict[str, Any]:
    """Build the single-source Kontakt 8.13 ABI manifest dict."""
    sym_rows = _read_tsv(repo_root / "docs/re/ksp/SYMBOLS.tsv")
    sym_by_cat: dict[str, list[dict[str, str]]] = collections.defaultdict(list)
    for r in sym_rows:
        sym_by_cat[r.get("category", "")].append(r)

    builtins_path = repo_root / "crates/script/ksp/src/builtins.rs"
    builtins = rust_scan.parse_ksp_builtins_rs(builtins_path.read_text(encoding="utf-8", errors="ignore"))
    builtin_by_name = {b.name: b for b in builtins}

    k8_names_path = repo_root / "crates/script/ksp/data/kontakt-8.13.1-names.txt"
    k8_names = {
        l.strip()
        for l in k8_names_path.read_text(encoding="utf-8", errors="ignore").splitlines()
        if l.strip() and not l.startswith("#")
    }
    re_strings = _scan_kontakt_re_strings(kontakt_re_dir)

    # Binding TSVs (law, display, clamp, fx ownership)
    bind_dir = repo_root / "docs/re/kontakt-bindings"
    law_pars: set[str] = set()
    fx_owner_pars: dict[str, set[str]] = collections.defaultdict(set)
    par_to_fx_owner: dict[str, str] = {}
    disp_pars: set[str] = set()
    clamp_pars: set[str] = set()

    if bind_dir.is_dir():
        for p in sorted(bind_dir.glob("*.tsv")):
            text = p.read_text(encoding="utf-8", errors="ignore")
            if p.name == "engine-par-disp.tsv":
                pending = {
                    tok.lstrip("$").upper()
                    for l in text.splitlines()
                    if l.startswith("# pending:")
                    for tok in l[len("# pending:") :].split()
                }
                for l in text.splitlines():
                    if l and not l.startswith("#"):
                        col0 = l.split("\t", 1)[0].strip()
                        if col0.startswith("$"):
                            disp_pars.add(col0.lstrip("$").upper())
                disp_pars -= pending
            else:
                for l in text.splitlines():
                    if not l or l.startswith("#"):
                        continue
                    cols = l.split("\t")
                    if cols[0].startswith("$"):
                        law_pars.add(cols[0].lstrip("$").upper())
                    if p.name == "engine_par_clamp.tsv":
                        for col in (cols[0], cols[3] if len(cols) > 3 else ""):
                            if col.startswith("$ENGINE_PAR_"):
                                clamp_pars.add(col.lstrip("$").upper())
            if p.name.startswith("fx_"):
                for r in _read_tsv(p):
                    if r.get("class") != "BParFX" and r.get("par"):
                        bare = r["par"].lstrip("$").upper()
                        fx_name = r.get("effect", "").removeprefix("Effects/")
                        fx_owner_pars[_key_of(fx_name)].add(bare)
                        par_to_fx_owner.setdefault(bare, fx_name)

    # 1. Commands (267): 262 non-var builtins + 5 extra from SYMBOLS.tsv
    sym_cmd_map = {
        r["name"].strip().rstrip("()"): r for r in sym_by_cat["command"] if not r["name"].startswith("ui_")
    }
    cmd_names = sorted({b.name for b in builtins if b.name[0] not in "$%~@!"} | set(_EXTRA_KSP_COMMANDS))
    commands: list[dict[str, Any]] = []
    for name in cmd_names:
        b = builtin_by_name.get(name)
        s = sym_cmd_map.get(name, {})
        commands.append(
            {
                "name": name,
                "signature": s.get("signature", ""),
                "section": s.get("section", ""),
                "restriction": s.get("restriction", ""),
                "in_builtins": b is not None,
                "action": "" if (b is None or b.is_special) else b.variant,
                "vm_special": bool(b and b.is_special),
            }
        )

    # 2. Built-in vars & arrays (71): 66 var/array builtins + 5 K8.13 names
    sym_var_map = {r["name"].strip().upper(): r for r in sym_by_cat["variable"] + sym_by_cat["constant"]}
    var_names = sorted({b.name for b in builtins if b.name[0] in "$%~@!"} | set(_EXTRA_KSP_VARS))
    variables: list[dict[str, Any]] = []
    for name in var_names:
        b = builtin_by_name.get(name)
        bare = name.lstrip("$%~@!").upper()
        s = sym_var_map.get(name.upper(), sym_var_map.get("$" + bare, {}))
        variables.append(
            {
                "name": name,
                "bare": bare,
                "sigil": name[0],
                "in_builtins": b is not None,
                "action": "" if (b is None or b.is_special) else b.variant,
                "in_k8_binary": (bare in k8_names) or (bare in re_strings),
                "section": s.get("section", ""),
            }
        )

    # 3. Callbacks (16)
    sym_cb_map = {r["name"].removeprefix("on ").strip(): r for r in sym_by_cat["callback"]}
    callbacks: list[dict[str, Any]] = []
    for cb in _CANONICAL_KSP_CALLBACKS:
        s = sym_cb_map.get(cb, {})
        callbacks.append(
            {
                "name": cb,
                "header": f"on {cb}",
                "since": s.get("since", ""),
            }
        )

    # 4. Concrete $ENGINE_PAR_* (708) — strictly separated from $ZONE_PAR_* and templates!
    sym_ep_map = {
        r["name"].lstrip("$").upper(): r
        for r in sym_by_cat["engine_par"]
        if "#" not in r["name"] and "<" not in r["name"]
    }
    concrete_engine_pars = sorted(
        n for n in k8_names if n.startswith("ENGINE_PAR_") and not n.startswith("ZONE_PAR_")
    )
    engine_pars: list[dict[str, Any]] = []
    for bare in concrete_engine_pars:
        s = sym_ep_map.get(bare, {})
        engine_pars.append(
            {
                "name": f"${bare}",
                "bare": bare,
                "in_k8_binary": True,
                "verified_in_re_cache": bare in re_strings if re_strings else False,
                "has_law": bare in law_pars,
                "has_disp": bare in disp_pars,
                "has_clamp": bare in clamp_pars,
                "fx_owner": par_to_fx_owner.get(bare, ""),
                "section": s.get("section", ""),
            }
        )

    # 5. $EVENT_PAR_* (34), $CONTROL_PAR_* (94), $ZONE_PAR_* (19), $LOOP_PAR_* (6), UI controls (16)
    def _simple_par_list(cat: str) -> list[dict[str, Any]]:
        out = []
        seen: set[str] = set()
        for r in sorted(sym_by_cat[cat], key=lambda x: x["name"]):
            name = r["name"].strip()
            bare = name.lstrip("$%~@!").upper()
            if bare in seen:
                continue
            seen.add(bare)
            out.append(
                {
                    "name": name,
                    "bare": bare,
                    "in_k8_binary": (bare in k8_names) or (bare in re_strings),
                    "section": r.get("section", ""),
                }
            )
        return out

    event_pars = _simple_par_list("event_par")
    control_pars = _simple_par_list("control_par")
    zone_pars = _simple_par_list("zone_par")
    loop_pars = _simple_par_list("loop_par")
    ui_controls = [
        {"name": r["name"].strip(), "section": r.get("section", "")}
        for r in sorted(sym_by_cat["ui_control"], key=lambda x: x["name"])
    ]

    # 6. Modulation targets (168) from modulation-targets.tsv
    mod_rows = _read_tsv(repo_root / "docs/parity/snapshots/modulation-targets.tsv")
    mod_targets: list[dict[str, Any]] = []
    for r in mod_rows:
        param = r.get("param", "").strip()
        if not param:
            continue
        notes = r.get("notes", "")
        need_uni = "need_uni=1" in notes
        unregistered = param == "UNREGISTERED"
        tid_str = r["target_id"].strip()
        tid_int = int(tid_str) if tid_str.isdigit() else -1
        mod_targets.append(
            {
                "target_id": tid_int,
                "target_id_str": tid_str,
                "param": f"UNREGISTERED_{tid_str}" if unregistered else param,
                "raw_param": param,
                "unregistered": unregistered,
                "template": r.get("template", ""),
                "need_uni": need_uni,
                "unproved_in_re": "UNPROVED" in notes,
            }
        )
    mod_targets.sort(key=lambda x: (x["target_id"] < 0, x["target_id"], x["param"]))

    # 7. FX modules (from effects.rs MODULES) + Modulator classes (from ser_classes.tsv)
    fx_modules: list[dict[str, Any]] = []
    eff_path = repo_root / "crates/format/kontakt/src/effects.rs"
    if eff_path.is_file():
        src = rust_scan.strip_rust_comments(eff_path.read_text(encoding="utf-8", errors="ignore"))
        idx = src.find("const MODULES")
        if idx != -1:
            end = src.find("];", idx)
            table = src[idx:end]
            binding_alias = {
                "Reverb": "galoisreverb",
                "Replika": "rdelay",
                "Stereo Modeller": "stereo",
                "Supercharger": "superchargergt",
                "Hilbert Limiter": "transparentlimiter",
            }
            for m in re.finditer(
                r'(fx|model)\((0x[0-9a-f]+|&crate::[\w:]+),\s*"([^"]+)",\s*[^\n]*?(Read|Unread|\|s\|)',
                table,
            ):
                name = m.group(3)
                words = [w for w in re.findall(r"[a-z0-9]+", name.lower()) if w != "legacy"]
                slug = "reverb2" if name == "Reverb" else "_".join(words)
                bkey = binding_alias.get(name, _key_of(name))
                fx_modules.append(
                    {
                        "kind": "fx",
                        "name": name,
                        "slug": slug,
                        "binding_pars": sorted(fx_owner_pars.get(bkey, set())),
                    }
                )
    for r in _read_tsv(repo_root / "docs/re/kontakt-catalog/ser_classes.tsv"):
        cls = re.sub(r"^(class|struct) ", "", r.get("class", ""))
        if re.fullmatch(r"BPar(LFO|Env_\w+|EnvF|Glide|Arp|ExternalMod|InternalMod)|BZoneLevelEnv", cls):
            token = cls.split("_")[-1] if "_" in cls else cls.removeprefix("BPar").removeprefix("B")
            fx_modules.append(
                {
                    "kind": "modulator",
                    "name": cls,
                    "slug": token.lower(),
                    "binding_pars": [],
                }
            )

    return {
        "meta": {
            "schema_version": 1,
            "target": "Kontakt 8.13",
            "re_cache_used": bool(re_strings),
            "counts": {
                "commands": len(commands),
                "vars": len(variables),
                "callbacks": len(callbacks),
                "engine_pars": len(engine_pars),
                "event_pars": len(event_pars),
                "control_pars": len(control_pars),
                "zone_pars": len(zone_pars),
                "loop_pars": len(loop_pars),
                "ui_controls": len(ui_controls),
                "mod_targets": len(mod_targets),
                "fx_modules": len(fx_modules),
            },
        },
        "commands": commands,
        "vars": variables,
        "callbacks": callbacks,
        "engine_pars": engine_pars,
        "event_pars": event_pars,
        "control_pars": control_pars,
        "zone_pars": zone_pars,
        "loop_pars": loop_pars,
        "ui_controls": ui_controls,
        "mod_targets": mod_targets,
        "fx_modules": fx_modules,
    }


def _extract_uvi_re_lua_and_rtti(
    re_dir: pathlib.Path | None,
) -> tuple[dict[str, list[str]], set[str], list[str]]:
    """Extract Lua function signatures, RE-observed callback names, and `uvi::*` RTTI classes from UVI RE cache."""
    lua_sigs: dict[str, list[str]] = {}
    re_callbacks: set[str] = set()
    rtti_classes: list[str] = []

    if not re_dir or not re_dir.is_dir():
        return lua_sigs, re_callbacks, rtti_classes

    strings_tsv = re_dir / "strings.tsv"
    if strings_tsv.is_file():
        with strings_tsv.open("r", encoding="utf-8", errors="ignore") as f:
            for line in f:
                # Embedded Lua chunks live in .data and contain Lua function definitions
                if "\t.data\t" not in line or "function " not in line:
                    continue
                cols = line.split("\t", 4)
                if len(cols) < 5:
                    continue
                raw = cols[4].replace("\\n", "\n").replace("\\t", "\t")
                if "-- end-user API functions" in raw or "-- wrap API callbacks" in raw or "uvi.midistate" in raw:
                    for m in re.finditer(
                        r"^\s*(?:local\s+)?function\s+([A-Za-z_][A-Za-z0-9_.:]*)\s*\(([^)]*)\)",
                        raw,
                        re.M,
                    ):
                        fn = m.group(1)
                        params = [a.strip() for a in m.group(2).split(",") if a.strip()]
                        lua_sigs[fn] = params
                    for cb in re.findall(r"\b(on[A-Z][A-Za-z0-9_]+)\b", raw):
                        re_callbacks.add(cb)

    vtables_tsv = re_dir / "vtables.tsv"
    if vtables_tsv.is_file():
        seen: set[str] = set()
        with vtables_tsv.open("r", encoding="utf-8", errors="ignore") as f:
            next(f, None)
            for line in f:
                if line.startswith("uvi::"):
                    cls = line.split("\t", 1)[0].strip()
                    if cls:
                        seen.add(cls)
        rtti_classes = sorted(seen)

    return lua_sigs, re_callbacks, rtti_classes


def extract_uvi_abi(
    repo_root: pathlib.Path = KONTRA_ROOT,
    uvi_re_dir: pathlib.Path | None = None,
    existing_abi_path: pathlib.Path | None = None,
) -> dict[str, Any]:
    """Build the single-source UVI Workstation 4.0.9 ABI manifest dict."""
    ref_rows = _read_tsv(repo_root / "docs/parity/snapshots/uvi-reference.tsv")

    re_sigs, re_cbs, rtti_classes = _extract_uvi_re_lua_and_rtti(uvi_re_dir)

    # Preserve RE-extracted signatures & RTTI classes from existing uvi_abi.toml when RE cache is absent
    prev_sigs: dict[str, list[str]] = {}
    prev_rtti: list[str] = []
    if not re_sigs and existing_abi_path and existing_abi_path.is_file():
        prev = toml_io.load_toml(existing_abi_path)
        for item in prev.get("lua_globals", []) + prev.get("lua_callbacks", []):
            if item.get("params"):
                prev_sigs[item["name"]] = list(item["params"])
        prev_rtti = list(prev.get("rtti", {}).get("classes", []))

    effective_sigs = re_sigs or prev_sigs
    effective_rtti = rtti_classes or prev_rtti
    rtti_leaf_map = {c.rsplit("::", 1)[-1]: c for c in effective_rtti}

    # Separate official callbacks vs globals, classes/members, elements/params
    official_callbacks: dict[str, dict[str, str]] = {}
    official_globals: dict[str, dict[str, str]] = {}
    classes_map: dict[str, dict[str, Any]] = {}
    elements_map: dict[str, dict[str, Any]] = {}
    element_params: dict[str, set[str]] = collections.defaultdict(set)

    for r in ref_rows:
        kind = r.get("kind", "")
        group = r.get("group", "")
        owner = r.get("owner", "")
        name = r.get("name", "")
        display = r.get("display", "")
        source = r.get("source", "")
        if kind == "function":
            if group == "Event callbacks":
                official_callbacks[name] = {"group": group, "source": source}
            else:
                official_globals[name] = {"group": group, "source": source}
        elif kind == "member":
            cls = classes_map.setdefault(owner, {"name": owner, "group": group, "source": source, "members": []})
            cls["members"].append(name)
        elif kind == "element":
            elements_map[name] = {
                "name": name,
                "group": group,
                "display": display,
                "source": source,
                "rtti_class": rtti_leaf_map.get(name, ""),
            }
        elif kind == "param":
            element_params[owner].add(name)

    lua_callbacks: list[dict[str, Any]] = []
    for name in sorted(set(official_callbacks) | set(_UVI_RE_CALLBACKS)):
        info = official_callbacks.get(name)
        # Internal runtime wrapper exposes `_onNote(e)` etc.
        params = effective_sigs.get(f"_{name}", effective_sigs.get(name, []))
        lua_callbacks.append(
            {
                "name": name,
                "official": info is not None,
                "in_re_binary": (name in re_cbs) or (f"_{name}" in effective_sigs) or (name in _UVI_RE_CALLBACKS),
                "params": params,
                "source": info["source"] if info else "re:uviworkstation-4.0.9",
            }
        )

    lua_globals: list[dict[str, Any]] = []
    for name in sorted(set(official_globals) | set(_UVI_RE_GLOBALS)):
        info = official_globals.get(name)
        params = effective_sigs.get(name, [])
        lua_globals.append(
            {
                "name": name,
                "group": info["group"] if info else "RE-Internal",
                "official": info is not None,
                "params": params,
                "signature_verified": bool(params) or (name in effective_sigs),
                "source": info["source"] if info else "re:uviworkstation-4.0.9",
            }
        )

    lua_classes: list[dict[str, Any]] = []
    total_members = 0
    for owner in sorted(classes_map):
        c = classes_map[owner]
        members = sorted(set(c["members"]))
        total_members += len(members)
        lua_classes.append(
            {
                "name": owner,
                "group": c["group"],
                "members": members,
                "source": c["source"],
            }
        )

    xml_elements: list[dict[str, Any]] = []
    total_params = 0
    for el_name in sorted(elements_map):
        e = elements_map[el_name]
        attrs = sorted(element_params.get(el_name, set()))
        total_params += len(attrs)
        xml_elements.append(
            {
                "name": el_name,
                "group": e["group"],
                "display": e["display"],
                "rtti_class": e["rtti_class"],
                "attrs": attrs,
                "source": e["source"],
            }
        )

    return {
        "meta": {
            "schema_version": 1,
            "target": "UVI Workstation 4.0.9",
            "re_cache_used": bool(re_sigs or rtti_classes),
            "counts": {
                "lua_callbacks": len(lua_callbacks),
                "lua_callbacks_official": len(official_callbacks),
                "lua_globals": len(lua_globals),
                "lua_globals_official": len(official_globals),
                "lua_classes": len(lua_classes),
                "lua_members": total_members,
                "xml_elements": len(xml_elements),
                "xml_element_attrs": total_params,
                "rtti_classes": len(effective_rtti),
            },
        },
        "rtti": {
            "classes": effective_rtti,
        },
        "lua_callbacks": lua_callbacks,
        "lua_globals": lua_globals,
        "lua_classes": lua_classes,
        "xml_elements": xml_elements,
    }


def write_abi_manifests(
    repo_root: pathlib.Path = KONTRA_ROOT,
    kontakt_re_dir: pathlib.Path | None = None,
    uvi_re_dir: pathlib.Path | None = None,
    out_dir: pathlib.Path | None = None,
) -> tuple[pathlib.Path, pathlib.Path]:
    out = out_dir or (repo_root / "docs/parity")
    k_path = out / "kontakt_abi.toml"
    u_path = out / "uvi_abi.toml"

    k_abi = extract_kontakt_abi(repo_root=repo_root, kontakt_re_dir=kontakt_re_dir)
    u_abi = extract_uvi_abi(repo_root=repo_root, uvi_re_dir=uvi_re_dir, existing_abi_path=u_path)

    toml_io.dump_toml(
        k_path,
        k_abi,
        header_comment="Generated by tools/parity_ledger/abi_extract.py — DO NOT EDIT BY HAND.\nSingle-source Kontakt 8.13 Binary ABI Manifest.",
    )
    toml_io.dump_toml(
        u_path,
        u_abi,
        header_comment="Generated by tools/parity_ledger/abi_extract.py — DO NOT EDIT BY HAND.\nSingle-source UVI Workstation 4.0.9 Binary ABI Manifest.",
    )
    return k_path, u_path


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="Extract Kontakt 8.13 & UVI Workstation 4.0.9 ABI manifests.")
    ap.add_argument("--kontakt-re-dir", default=os.environ.get("KONTRA_KONTAKT_RE_DIR", ""), help="Optional Kontakt RE cache dir")
    ap.add_argument("--uvi-re-dir", default=os.environ.get("KONTRA_UVI_RE_DIR", ""), help="Optional UVI RE cache dir")
    ap.add_argument("--out-dir", default="", help="Output directory (defaults to docs/parity)")
    args = ap.parse_args(argv)

    k_re = pathlib.Path(args.kontakt_re_dir) if args.kontakt_re_dir else None
    u_re = pathlib.Path(args.uvi_re_dir) if args.uvi_re_dir else None
    out_dir = pathlib.Path(args.out_dir) if args.out_dir else None

    k_path, u_path = write_abi_manifests(kontakt_re_dir=k_re, uvi_re_dir=u_re, out_dir=out_dir)
    k_data = toml_io.load_toml(k_path)
    u_data = toml_io.load_toml(u_path)
    print(f"Wrote {k_path}: {k_data['meta']['counts']}")
    print(f"Wrote {u_path}: {u_data['meta']['counts']}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
