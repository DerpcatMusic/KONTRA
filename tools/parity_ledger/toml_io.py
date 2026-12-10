"""Zero-dependency deterministic TOML reader (`tomllib`) and writer."""

from __future__ import annotations

import pathlib
import re
import tomllib
from typing import Any

_BARE_KEY_RE = re.compile(r"^[A-Za-z0-9_-]+$")


def load_toml(path: pathlib.Path) -> dict[str, Any]:
    return tomllib.loads(path.read_text(encoding="utf-8"))


def loads_toml(text: str) -> dict[str, Any]:
    return tomllib.loads(text)


def _fmt_key(key: str) -> str:
    if _BARE_KEY_RE.match(key):
        return key
    return _fmt_str(key)


def _fmt_str(val: str) -> str:
    escaped = (
        val.replace("\\", "\\\\")
        .replace('"', '\\"')
        .replace("\b", "\\b")
        .replace("\t", "\\t")
        .replace("\n", "\\n")
        .replace("\f", "\\f")
        .replace("\r", "\\r")
    )
    return f'"{escaped}"'


def _fmt_val(val: Any) -> str:
    if isinstance(val, bool):
        return "true" if val else "false"
    if isinstance(val, int):
        return str(val)
    if isinstance(val, float):
        return repr(val)
    if isinstance(val, str):
        return _fmt_str(val)
    if isinstance(val, (list, tuple)):
        return "[" + ", ".join(_fmt_val(x) for x in val) + "]"
    if isinstance(val, dict):
        items = ", ".join(f"{_fmt_key(str(k))} = {_fmt_val(v)}" for k, v in val.items() if v is not None)
        return "{ " + items + " }" if items else "{}"
    raise TypeError(f"Unsupported TOML value type: {type(val)!r}")


def dumps_toml(data: dict[str, Any], header_comment: str = "") -> str:
    """Serialize a structured dict (scalars, tables, and array-of-tables) into canonical TOML."""
    lines: list[str] = []
    if header_comment:
        for line in header_comment.splitlines():
            lines.append(f"# {line}" if line else "#")
        lines.append("")

    def emit_table(prefix: list[str], tbl: dict[str, Any]) -> None:
        scalars: list[tuple[str, Any]] = []
        subtables: list[tuple[str, dict[str, Any]]] = []
        array_tables: list[tuple[str, list[dict[str, Any]]]] = []
        for k, v in tbl.items():
            if v is None:
                continue
            if isinstance(v, dict):
                subtables.append((k, v))
            elif isinstance(v, list) and v and all(isinstance(x, dict) for x in v):
                array_tables.append((k, v))
            else:
                scalars.append((k, v))

        if prefix and (scalars or (not subtables and not array_tables)):
            lines.append("[" + ".".join(_fmt_key(p) for p in prefix) + "]")
        for k, v in scalars:
            lines.append(f"{_fmt_key(k)} = {_fmt_val(v)}")
        if scalars and (subtables or array_tables):
            lines.append("")

        for k, sub in subtables:
            emit_table(prefix + [k], sub)
            if lines and lines[-1] != "":
                lines.append("")

        for k, arr in array_tables:
            arr_hdr = "[[" + ".".join(_fmt_key(p) for p in (prefix + [k])) + "]]"
            for item in arr:
                lines.append(arr_hdr)
                for ik, iv in item.items():
                    if iv is None:
                        continue
                    lines.append(f"{_fmt_key(ik)} = {_fmt_val(iv)}")
                lines.append("")

    emit_table([], data)
    while lines and lines[-1] == "":
        lines.pop()
    return "\n".join(lines) + "\n"


def dump_toml(path: pathlib.Path, data: dict[str, Any], header_comment: str = "") -> None:
    text = dumps_toml(data, header_comment=header_comment)
    # Round-trip sanity check so we never emit invalid TOML.
    tomllib.loads(text)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
