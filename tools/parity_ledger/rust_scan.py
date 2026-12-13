"""Comment-stripping and structural code analyzers for Rust, KSP, and Lua.

Anti-Goodharting guarantees:
- Comments (`//`, `/* */`, `--`, `--[[ ]]`, `{ }`) are NEVER matched as code.
- `NeedsIr(...)` and `Sidechain` entries in `modulation.rs` NEVER count as wired.
- `MockHost` tests NEVER count as real-Engine behavioral proofs.
- `report: nothing` UVI modules and fabricated UVI XML tags/attrs are explicitly surfaced.
"""

from __future__ import annotations

import pathlib
import re
from dataclasses import dataclass, field


def _match_rust_char_literal(text: str, i: int) -> int:
    """If `text[i:]` starts a Rust char/byte-char literal (`'a'`, `'"'`, `'\\''`, `b'"'`, `'\\u{...}'`),
    return the end index after the closing quote; otherwise return -1 (so lifetimes like `'a` are skipped)."""
    n = len(text)
    j = i
    if text[j] == "b" and j + 1 < n and text[j + 1] == "'":
        if i > 0 and (text[i - 1].isalnum() or text[i - 1] == "_"):
            return -1
        j += 1
    if text[j] != "'" or j + 2 >= n:
        return -1
    if text[j + 1] == "\\":
        # Escaped char: '\'', '\"', '\\', '\n', '\xHH', '\u{HHHH}'
        k = j + 2
        if k < n and text[k] == "u" and k + 1 < n and text[k + 1] == "{":
            close_b = text.find("}", k + 2)
            if close_b != -1 and close_b + 1 < n and text[close_b + 1] == "'":
                return close_b + 2
            return -1
        if k < n and text[k] == "x" and k + 3 < n and text[k + 3] == "'":
            return k + 4
        if k + 1 < n and text[k + 1] == "'":
            return k + 2
        return -1
    if text[j + 1] != "'" and text[j + 1] != "\n" and text[j + 2] == "'":
        return j + 3
    return -1


def _match_rust_raw_string(text: str, i: int) -> tuple[int, int, int] | None:
    """If `text[i:]` starts a Rust raw string (`r"..."`, `r#"..."#`, `br#"..."#`),
    return `(content_start, content_end, full_end)`; otherwise return None."""
    n = len(text)
    ch = text[i]
    if ch not in ("r", "b"):
        return None
    if not (
        (ch == "r" and i + 1 < n and text[i + 1] in ('"', "#"))
        or (ch == "b" and i + 2 < n and text[i + 1] == "r" and text[i + 2] in ('"', "#"))
    ):
        return None
    if i > 0 and (text[i - 1].isalnum() or text[i - 1] == "_"):
        return None
    j = i + (2 if ch == "b" else 1)
    hashes = 0
    while j < n and text[j] == "#":
        hashes += 1
        j += 1
    if j < n and text[j] == '"':
        content_start = j + 1
        close = '"' + "#" * hashes
        end = text.find(close, content_start)
        if end == -1:
            return (content_start, n, n)
        return (content_start, end, end + len(close))
    return None


def strip_rust_comments(text: str) -> str:
    """Remove Rust line (`//`) and nested block (`/* ... */`) comments while preserving strings & line numbers."""
    out: list[str] = []
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        # Char/byte-char literal ('"', '\'', b'"') — MUST precede '"' string check!
        if ch in ("'", "b"):
            char_end = _match_rust_char_literal(text, i)
            if char_end != -1:
                out.append(text[i:char_end])
                i = char_end
                continue
        # Raw string literals: r"...", r#"..."#, br"...", br#"..."#
        raw = _match_rust_raw_string(text, i)
        if raw is not None:
            _, _, full_end = raw
            out.append(text[i:full_end])
            i = full_end
            continue
        # Regular string literal "..."
        if ch == '"':
            start = i
            i += 1
            while i < n:
                if text[i] == "\\" and i + 1 < n:
                    i += 2
                elif text[i] == '"':
                    i += 1
                    break
                else:
                    i += 1
            out.append(text[start:i])
            continue
        # Line comment //
        if ch == "/" and i + 1 < n and text[i + 1] == "/":
            i += 2
            while i < n and text[i] != "\n":
                i += 1
            continue
        # Block comment /* ... */ (supports Rust nesting)
        if ch == "/" and i + 1 < n and text[i + 1] == "*":
            depth = 1
            i += 2
            while i < n and depth > 0:
                if text[i] == "/" and i + 1 < n and text[i + 1] == "*":
                    depth += 1
                    i += 2
                elif text[i] == "*" and i + 1 < n and text[i + 1] == "/":
                    depth -= 1
                    i += 2
                else:
                    if text[i] == "\n":
                        out.append("\n")
                    i += 1
            continue
        out.append(ch)
        i += 1
    return "".join(out)


def strip_lua_comments(text: str) -> str:
    """Remove Lua `--` and `--[=[ ... ]=]` comments while preserving strings & line numbers."""
    out: list[str] = []
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        # Quoted strings
        if ch in ('"', "'"):
            quote = ch
            start = i
            i += 1
            while i < n:
                if text[i] == "\\" and i + 1 < n:
                    i += 2
                elif text[i] == quote:
                    i += 1
                    break
                else:
                    i += 1
            out.append(text[start:i])
            continue
        # Long bracket string [=*[ ... ]=*]
        if ch == "[" and i + 1 < n and text[i + 1] in ("[", "="):
            j = i + 1
            eqs = 0
            while j < n and text[j] == "=":
                eqs += 1
                j += 1
            if j < n and text[j] == "[":
                close = "]" + "=" * eqs + "]"
                end = text.find(close, j + 1)
                if end == -1:
                    out.append(text[i:])
                    break
                end += len(close)
                out.append(text[i:end])
                i = end
                continue
        # Lua comment --
        if ch == "-" and i + 1 < n and text[i + 1] == "-":
            j = i + 2
            if j < n and text[j] == "[":
                k = j + 1
                eqs = 0
                while k < n and text[k] == "=":
                    eqs += 1
                    k += 1
                if k < n and text[k] == "[":
                    close = "]" + "=" * eqs + "]"
                    end = text.find(close, k + 1)
                    if end == -1:
                        out.append("\n" * text[i:].count("\n"))
                        break
                    out.append("\n" * text[i : end + len(close)].count("\n"))
                    i = end + len(close)
                    continue
            while i < n and text[i] != "\n":
                i += 1
            continue
        out.append(ch)
        i += 1
    return "".join(out)


def strip_ksp_comments(text: str) -> str:
    """Remove KSP `{ ... }` block comments and `//` line comments while preserving strings."""
    out: list[str] = []
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        if ch == '"':
            start = i
            i += 1
            while i < n:
                if text[i] == "\\" and i + 1 < n:
                    i += 2
                elif text[i] == '"':
                    i += 1
                    break
                else:
                    i += 1
            out.append(text[start:i])
            continue
        if ch == "{":
            i += 1
            while i < n and text[i] != "}":
                if text[i] == "\n":
                    out.append("\n")
                i += 1
            if i < n and text[i] == "}":
                i += 1
            continue
        if ch == "/" and i + 1 < n and text[i + 1] == "/":
            i += 2
            while i < n and text[i] != "\n":
                i += 1
            continue
        out.append(ch)
        i += 1
    return "".join(out)


def strip_comments_for_path(path: pathlib.Path, text: str) -> str:
    suf = path.suffix.lower()
    if suf == ".rs":
        return strip_rust_comments(text)
    if suf == ".lua":
        return strip_lua_comments(text)
    if suf in (".ksp", ".kspp"):
        return strip_ksp_comments(text)
    return text


# ------------------------------------------------------------------ Kontakt modulation.rs parser
_WIRED_MOD_KINDS = frozenset(
    {
        "Voice",
        "Wavetable",
        "Modulator",
        "FilterCutoff",
        "FilterResonance",
        "EqGain",
        "Effect",
        "UnipolarShaper",
        "Send",
    }
)
_UNWIRED_MOD_KINDS = frozenset({"NeedsIr", "Sidechain"})


@dataclass(frozen=True)
class ModTargetImpl:
    target_id: int
    param: str
    signed: bool
    kind: str
    wired: bool
    detail: str = ""


def parse_kontakt_modulation_rs(text: str) -> dict[str, ModTargetImpl]:
    """Parse `crates/format/kontakt/src/modulation.rs` TARGETS structurally.

    `NeedsIr(...)` and `Sidechain` ALWAYS produce `wired=False`.
    """
    clean = strip_rust_comments(text)
    m = re.search(r"targets!\s*\{(.*?)\n\}", clean, re.S)
    if not m:
        return {}
    body = m.group(1)
    out: dict[str, ModTargetImpl] = {}
    # Match each tuple `(id, "param", signed, Kind...)`
    entry_re = re.compile(
        r'\(\s*(\d+)\s*,\s*"([^"]+)"\s*,\s*(true|false)\s*,\s*([A-Za-z_][A-Za-z0-9_]*)([^,\n]*(?:\{[^}]*\}|\([^)]*\))?)\s*\)\s*,?'
    )
    for em in entry_re.finditer(body):
        tid = int(em.group(1))
        param = em.group(2)
        signed = em.group(3) == "true"
        kind = em.group(4)
        detail = em.group(5).strip()
        wired = kind in _WIRED_MOD_KINDS and kind not in _UNWIRED_MOD_KINDS
        out[param] = ModTargetImpl(
            target_id=tid,
            param=param,
            signed=signed,
            kind=kind,
            wired=wired,
            detail=detail,
        )
    return out


# ------------------------------------------------------------------ Kontakt builtins.rs parser
@dataclass(frozen=True)
class KspBuiltinDef:
    variant: str
    name: str
    args: tuple[str, ...]
    optional: int
    ret: str
    is_special: bool


def parse_ksp_builtins_rs(text: str) -> list[KspBuiltinDef]:
    clean = strip_rust_comments(text)
    m = re.search(r"builtins!\s*\{(.*)\}", clean, re.S)
    if not m:
        return []
    body = m.group(1)
    out: list[KspBuiltinDef] = []
    for section, is_special in (("specials", True), ("actions", False)):
        sm = re.search(rf"\b{section}\s*\{{(.*?)\}}", body, re.S)
        if not sm:
            continue
        for em in re.finditer(
            r'([A-Z][A-Za-z0-9_]*)\s+"([^"]+)"\s+\[([^\]]*)\]\s+(\d+)\s+([A-Za-z]+)\s*;',
            sm.group(1),
        ):
            args = tuple(em.group(3).split())
            out.append(
                KspBuiltinDef(
                    variant=em.group(1),
                    name=em.group(2),
                    args=args,
                    optional=int(em.group(4)),
                    ret=em.group(5),
                    is_special=is_special,
                )
            )
    return out


# ------------------------------------------------------------------ Kontakt runtime.rs no-op / dead-store scanner
def parse_kontakt_runtime_noops(text: str) -> set[str]:
    """Extract Action variant names mapped directly to `=> ()` (silent no-op) in Rust code."""
    clean = strip_rust_comments(text)
    noops: set[str] = set()
    # Match `Action::A | Action::B ... => (),`
    arm_re = re.compile(r"((?:Action::[A-Za-z0-9_]+\s*\|\s*)*Action::[A-Za-z0-9_]+)\s*=>\s*\(\s*\)\s*,", re.S)
    for m in arm_re.finditer(clean):
        for act in re.findall(r"Action::([A-Za-z0-9_]+)", m.group(1)):
            noops.add(act)
    return noops


# ------------------------------------------------------------------ UVI Rust module & attr scanner
@dataclass(frozen=True)
class UviModuleImpl:
    const_name: str
    tag: str
    attrs: tuple[str, ...]
    report_fn: str
    file: str


def parse_uvi_modules_rs(text: str, rel_file: str = "") -> list[UviModuleImpl]:
    """Parse `pub static NAME: UviModule = UviModule { ... };` blocks structurally."""
    clean = strip_rust_comments(text)
    out: list[UviModuleImpl] = []
    block_re = re.compile(
        r"pub\s+(?:crate\s+)?static\s+([A-Z0-9_]+)\s*:\s*UviModule\s*=\s*UviModule\s*\{(.*?)\n\};",
        re.S,
    )
    for m in block_re.finditer(clean):
        const_name = m.group(1)
        body = m.group(2)
        tag_m = re.search(r'\btag\s*:\s*"([^"]+)"', body)
        if not tag_m:
            continue
        tag = tag_m.group(1)
        rep_m = re.search(r"\breport\s*:\s*([A-Za-z0-9_:]+)", body)
        report_fn = rep_m.group(1) if rep_m else ""
        attrs_m = re.search(r"\battrs\s*:\s*&\[(.*?)\]", body, re.S)
        attrs: list[str] = []
        if attrs_m:
            attrs = re.findall(r'Attr::[a-z_]+\(\s*"([^"]+)"', attrs_m.group(1))
        out.append(
            UviModuleImpl(
                const_name=const_name,
                tag=tag,
                attrs=tuple(attrs),
                report_fn=report_fn,
                file=rel_file,
            )
        )
    return out


@dataclass(frozen=True)
class UviTagAttrsRef:
    tag: str
    attrs: tuple[str, ...]
    file: str


def parse_uvi_oscillators_and_event_procs(text: str, rel_file: str = "") -> list[UviTagAttrsRef]:
    """Extract XML tag match arms and attribute string reads (`attr(..., "Name")` / `num(..., "Name")`) in UVI format code."""
    clean = strip_rust_comments(text)
    results: list[UviTagAttrsRef] = []
    # Find match arms like `"Organ" => ...` or `"Thorus" | "Chorus" => ...`
    arm_re = re.compile(r'((?:"[A-Za-z0-9_]+"(?:\s*\|\s*"[A-Za-z0-9_]+")*))\s*=>\s*\{', re.S)
    for m in arm_re.finditer(clean):
        tags = re.findall(r'"([A-Za-z0-9_]+)"', m.group(1))
        # Balanced brace extraction
        start = m.end()
        depth = 1
        i = start
        n = len(clean)
        while i < n and depth > 0:
            if clean[i] == "{":
                depth += 1
            elif clean[i] == "}":
                depth -= 1
            i += 1
        body = clean[start : max(start, i - 1)]
        # Find attribute helper calls: attr(node, "X"), num(node, "X", ...), flag(node, "X"),
        # float_attr(node, "X", ...), text(node, "X"), format!("Drawbar{i}")
        attrs = set(
            re.findall(
                r'\b(?:attr|num|flag|float_attr|int_attr|str_attr|text|attribute|bool_attr)\s*\([^,\n]+,\s*"([A-Za-z][A-Za-z0-9_]*)"',
                body,
            )
        )
        # Detect formatted indexed attrs like `format!("Drawbar{i}")`
        for prefix in re.findall(r'format!\(\s*"([A-Za-z][A-Za-z0-9_]*)\{', body):
            attrs.add(prefix + "1")
        for tag in tags:
            if tag[0].isupper():
                results.append(UviTagAttrsRef(tag=tag, attrs=tuple(sorted(attrs)), file=rel_file))
    return results


@dataclass
class UviSchemaAudit:
    fabricated_tags: list[dict[str, str]] = field(default_factory=list)
    fabricated_attrs: list[dict[str, str]] = field(default_factory=list)
    laundered_modules: list[dict[str, str]] = field(default_factory=list)


def audit_uvi_against_abi(
    repo_root: pathlib.Path,
    abi_elements: dict[str, set[str]],
) -> UviSchemaAudit:
    """Validate all UVI Rust format modules/oscillators/event_procs against `uvi_abi.toml`.

    Flags:
    - Fabricated XML tags not present in official UVI Workstation 4.0.9 elements.
    - Fabricated XML attributes not present on that element in `uvi_abi.toml`.
    - `report: nothing` on modules that cover fewer attributes than the ABI defines (diagnostic laundering).
    """
    audit = UviSchemaAudit()
    uvi_prog = repo_root / "crates/format/uvi/src/program"
    if not uvi_prog.is_dir():
        return audit

    # 1. Scan all UviModule definitions (models.rs, models/extra.rs, etc.)
    for p in sorted(uvi_prog.rglob("*.rs")):
        if p.name == "tests.rs":
            continue
        rel = p.relative_to(repo_root).as_posix()
        txt = p.read_text(errors="ignore")
        for mod in parse_uvi_modules_rs(txt, rel):
            if mod.tag not in abi_elements:
                audit.fabricated_tags.append({"tag": mod.tag, "file": rel, "const": mod.const_name})
                for a in mod.attrs:
                    audit.fabricated_attrs.append(
                        {"tag": mod.tag, "attr": a, "file": rel, "reason": "tag not in UVI 4.0.9 ABI"}
                    )
                continue
            valid = abi_elements[mod.tag]
            for a in mod.attrs:
                if a not in valid:
                    audit.fabricated_attrs.append(
                        {"tag": mod.tag, "attr": a, "file": rel, "reason": f"attr not in UVI 4.0.9 {mod.tag}"}
                    )
            if mod.report_fn == "nothing" and len(set(mod.attrs) & valid) < len(valid):
                audit.laundered_modules.append(
                    {
                        "tag": mod.tag,
                        "file": rel,
                        "const": mod.const_name,
                        "valid_attrs": str(len(set(mod.attrs) & valid)),
                        "abi_attrs": str(len(valid)),
                    }
                )

    # 2. Scan oscillators.rs & event_proc.rs match arms
    for sub in ("oscillators.rs", "event_proc.rs"):
        p = uvi_prog / sub
        if not p.is_file():
            continue
        rel = p.relative_to(repo_root).as_posix()
        txt = p.read_text(errors="ignore")
        for ref in parse_uvi_oscillators_and_event_procs(txt, rel):
            if ref.tag not in abi_elements:
                # Skip non-element XML helper tags if any (like Layer/Keygroup handled separately)
                if ref.tag in ("Program", "Layer", "Keygroup", "Zone", "Sample", "Bus", "EffectRack"):
                    continue
                audit.fabricated_tags.append({"tag": ref.tag, "file": rel, "const": sub})
                continue
            valid = abi_elements[ref.tag]
            for a in ref.attrs:
                if a not in valid and a not in ("Name", "Bypass", "DisplayName", "SamplePath", "Path", "ScriptPath"):
                    audit.fabricated_attrs.append(
                        {"tag": ref.tag, "attr": a, "file": rel, "reason": f"attr not in UVI 4.0.9 {ref.tag}"}
                    )
    return audit


# ------------------------------------------------------------------ Lua prelude signature parser
def parse_lua_functions(text: str) -> dict[str, list[str]]:
    """Parse non-comment Lua function definitions `function name(a, b)` -> {name: [args]}."""
    clean = strip_lua_comments(text)
    fns: dict[str, list[str]] = {}
    for m in re.finditer(r"^\s*(?:local\s+)?function\s+([A-Za-z_][A-Za-z0-9_.:]*)\s*\(([^)]*)\)", clean, re.M):
        name = m.group(1)
        args = [a.strip() for a in m.group(2).split(",") if a.strip()]
        fns[name] = args
    # Also catch `name = function(a, b)`
    for m in re.finditer(r"^\s*(?:local\s+)?([A-Za-z_][A-Za-z0-9_.]*)\s*=\s*function\s*\(([^)]*)\)", clean, re.M):
        name = m.group(1)
        args = [a.strip() for a in m.group(2).split(",") if a.strip()]
        fns.setdefault(name, args)
    return fns


# ------------------------------------------------------------------ Real-Engine test verifier
@dataclass(frozen=True)
class TestFunctionRef:
    file: str
    fn_name: str
    body: str
    uses_real_engine: bool
    uses_mock_host: bool


_REAL_ENGINE_MARKERS = (
    "Engine::new",
    "Rack::new",
    "kontra_host::instrument::build",
    "kontra_host::script::plan",
    "kontra_host::Rack",
    "load_instrument",
    "render_blocks",
    "run_ksp(",
    "run_lua(",
    "compile_and_run(",
    "harness(",
    "Harness::",
    "EngineHarness",
    "TestRack",
    "run_script(",
    "eval_ksp(",
    "boot_lua(",
    "engine.process(",
    "rack.process(",
)

_MOCK_HOST_MARKERS = (
    "struct MockHost",
    "impl HostApi for MockHost",
    "MockHost::",
)


def extract_rust_string_literals(rust_code: str) -> list[str]:
    """Extract decoded Rust string literals (regular & raw) excluding assertion/panic/log macro messages.

    Ensures Rust identifiers (`f32::abs()`, `Vec::push()`, `std::thread::spawn()`) and
    `assert!(..., "TODO: $ENGINE_PAR_...")` message strings NEVER falsely match KSP/Lua symbols.
    """
    n = len(rust_code)
    skip_spans: list[tuple[int, int]] = []
    macro_re = re.compile(
        r"\b(?:debug_)?(?:assert|assert_eq|assert_ne|panic|eprintln|println|unreachable|unimplemented|todo)\s*!\s*([(\[{])"
    )
    for m in macro_re.finditer(rust_code):
        open_ch = m.group(1)
        close_ch = {"(": ")", "[": "]", "{": "}"}[open_ch]
        j = m.end()
        depth = 1
        while j < n and depth > 0:
            ch = rust_code[j]
            if ch in ("'", "b"):
                cend = _match_rust_char_literal(rust_code, j)
                if cend != -1:
                    j = cend
                    continue
            raw = _match_rust_raw_string(rust_code, j)
            if raw is not None:
                j = raw[2]
                continue
            if ch == '"':
                j += 1
                while j < n:
                    if rust_code[j] == "\\" and j + 1 < n:
                        j += 2
                    elif rust_code[j] == '"':
                        j += 1
                        break
                    else:
                        j += 1
                continue
            if ch == open_ch:
                depth += 1
            elif ch == close_ch:
                depth -= 1
            j += 1
        skip_spans.append((m.start(), j))

    def _in_skip(pos: int) -> bool:
        return any(a <= pos < b for a, b in skip_spans)

    out: list[str] = []
    i = 0
    while i < n:
        ch = rust_code[i]
        if ch in ("'", "b"):
            cend = _match_rust_char_literal(rust_code, i)
            if cend != -1:
                i = cend
                continue
        raw = _match_rust_raw_string(rust_code, i)
        if raw is not None:
            cs, ce, full_end = raw
            if not _in_skip(i):
                out.append(rust_code[cs:ce])
            i = full_end
            continue
        if ch == '"':
            start = i
            i += 1
            buf: list[str] = []
            while i < n:
                if rust_code[i] == "\\" and i + 1 < n:
                    esc = rust_code[i + 1]
                    buf.append({"n": "\n", "t": "\t", "r": "\r", '"': '"', "\\": "\\"}.get(esc, esc))
                    i += 2
                elif rust_code[i] == '"':
                    i += 1
                    break
                else:
                    buf.append(rust_code[i])
                    i += 1
            if not _in_skip(start):
                out.append("".join(buf))
            continue
        i += 1
    return out


def extract_ksp_code_from_rust_test(body: str) -> str:
    """Return comment-stripped KSP script text embedded in non-assert string literals of a Rust test."""
    return "\n".join(strip_ksp_comments(s) for s in extract_rust_string_literals(body))


def extract_uvi_lua_from_rust_test(body: str) -> str:
    """Return comment-stripped Lua script text embedded in non-assert string literals of a Rust test.

    If a string literal is `<UVI4>` XML, extracts only `<script>...</script>` / `<![CDATA[...]]>` bodies.
    Skips KSP scripts (`on init ... end on`) so KSP calls like `wait(...)` never credit UVI Lua.
    """
    chunks: list[str] = []
    for s in extract_rust_string_literals(body):
        if "<UVI4" in s or "<Program" in s:
            for sm in re.finditer(r"<script[^>]*>(.*?)</script>", s, re.S | re.I):
                inner = sm.group(1)
                inner = re.sub(r"^\s*<!\[CDATA\[(.*?)\]\]>\s*$", r"\1", inner, flags=re.S)
                chunks.append(strip_lua_comments(inner))
        elif re.search(r"\bon\s+(?:init|note|release|controller|ui_control|ui_controls|listener|pgs_changed|async_complete|persistence_changed|poly_at|rpn|nrpn|ui_update|midi_in)\b", s, re.I) and "end on" in s.lower():
            continue
        else:
            chunks.append(strip_lua_comments(s))
    return "\n".join(chunks)


def extract_uvi_xml_from_rust_test(body: str) -> str:
    """Return UVI XML string literals embedded in non-assert string literals of a Rust test."""
    has_xml_harness = any(
        tok in body for tok in ("<UVI4", "<Program", "verify_insert_xml", "load_uvip_xml")
    )
    return "\n".join(
        s
        for s in extract_rust_string_literals(body)
        if (
            "<UVI4" in s
            or "<Program" in s
            or "<Keygroup" in s
            or "<Layer" in s
            or (has_xml_harness and re.search(r"<[A-Z][A-Za-z0-9_]+\b[^>]*>", s))
        )
    )


def extract_rust_test_functions(text: str, rel_file: str) -> list[TestFunctionRef]:
    """Extract non-ignored `#[test] fn name() { ... }` functions with comments stripped."""
    clean = strip_rust_comments(text)
    file_has_mock = any(m in clean for m in _MOCK_HOST_MARKERS)
    file_has_real_engine = any(m in clean for m in _REAL_ENGINE_MARKERS)
    out: list[TestFunctionRef] = []
    # Capture the ENTIRE contiguous attribute block preceding `fn name(...)` so #[ignore]
    # is caught whether it appears BEFORE or AFTER #[test]!
    attr_fn_re = re.compile(
        r"((?:#\[[^\]]+\]\s*)+)(?:pub\s+)?(?:async\s+)?fn\s+([A-Za-z0-9_]+)\s*\([^)]*\)[^{]*\{",
        re.S,
    )
    for m in attr_fn_re.finditer(clean):
        attrs = m.group(1)
        if not re.search(r"#\[(?:\w+::)*test\b", attrs):
            continue
        if re.search(r"#\[ignore\b", attrs):
            continue
        fn_name = m.group(2)
        start = m.end()
        depth = 1
        i = start
        n = len(clean)
        while i < n and depth > 0:
            ch = clean[i]
            if ch in ("'", "b"):
                cend = _match_rust_char_literal(clean, i)
                if cend != -1:
                    i = cend
                    continue
            raw = _match_rust_raw_string(clean, i)
            if raw is not None:
                i = raw[2]
                continue
            if ch == '"':
                i += 1
                while i < n:
                    if clean[i] == "\\" and i + 1 < n:
                        i += 2
                    elif clean[i] == '"':
                        i += 1
                        break
                    else:
                        i += 1
                continue
            if ch == "{":
                depth += 1
            elif ch == "}":
                depth -= 1
            i += 1
        body = clean[start : max(start, i - 1)]
        uses_mock = file_has_mock or ("MockHost" in body)
        # A test counts as real-engine ONLY if it does NOT use MockHost and the file/body exercises real Engine/Rack
        uses_real = (not uses_mock) and (
            file_has_real_engine or any(mk in body for mk in _REAL_ENGINE_MARKERS)
        )
        out.append(
            TestFunctionRef(
                file=rel_file,
                fn_name=fn_name,
                body=body,
                uses_real_engine=uses_real,
                uses_mock_host=uses_mock,
            )
        )
    return out
