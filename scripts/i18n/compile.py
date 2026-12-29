#!/usr/bin/env python3
"""Join PO sources into runtime JSON catalogs (sparse + English-fallback pattern, stdlib only).

Source of truth: packages/i18n/locales/en/messages.po (msgctxt -> msgid).
Each target locale PO is joined by msgctxt; an entry is compiled only when:
  - it is not flagged `#, fuzzy` (never approved -> never compiled),
  - its msgstr is non-empty (sparse targets fall back to English),
  - its msgid matches the current source msgid (stale -> omitted).

Placeholders ({name}, <0> slots) must match msgid exactly, else --write fails.

Usage:
  python3 scripts/i18n/compile.py --write   # refresh packages/i18n/locales/*/messages.json
  python3 scripts/i18n/compile.py --check   # exit 1 if committed JSON is stale
  python3 scripts/i18n/compile.py --locale es  # with --write, only that locale
"""
from __future__ import annotations

import argparse
import json
import re
import sys
from dataclasses import dataclass, field
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
I18N_DIR = REPO / "packages" / "i18n"
LOCALES_DIR = I18N_DIR / "locales"

# Must match SUPPORTED_LOCALES in packages/i18n/locales.ts (check.py enforces).
SUPPORTED_LOCALES = [
    "en", "es", "fr", "de", "pt-BR", "ja", "ko", "zh-CN", "zh-TW", "ru", "tr",
]

PLACEHOLDER_RE = re.compile(r"\{[A-Za-z0-9_]+\}|<[0-9]+>|</[0-9]+>")


@dataclass
class PoEntry:
    msgctxt: str | None
    msgid: str
    msgstr: str
    fuzzy: bool = False
    previous_msgid: str | None = None


def _unquote(token: str) -> str:
    """Strip one PO quoted string, resolving \\, \", \n, \t.

    Deliberately NOT codecs.unicode_escape: PO files are UTF-8 and literal
    non-ASCII (Paramètres, 日本語) must pass through untouched.
    """
    token = token.strip()
    if len(token) < 2 or not token.startswith('"') or not token.endswith('"'):
        return token
    inner = token[1:-1]
    out: list[str] = []
    i = 0
    while i < len(inner):
        ch = inner[i]
        if ch == "\\" and i + 1 < len(inner):
            nxt = inner[i + 1]
            out.append({"n": "\n", "t": "\t", '"': '"', "\\": "\\"}.get(nxt, nxt))
            i += 2
        else:
            out.append(ch)
            i += 1
    return "".join(out)


def parse_po(path: Path) -> list[PoEntry]:
    entries: list[PoEntry] = []
    msgctxt: str | None = None
    msgid: str | None = None
    msgstr: str | None = None
    fuzzy = False
    previous_msgid: str | None = None
    section: str | None = None  # msgctxt | msgid | msgstr
    seen_msgctxt: set[str] = set()

    def flush() -> None:
        nonlocal msgctxt, msgid, msgstr, fuzzy, previous_msgid, section
        if msgid is None and msgstr is None and msgctxt is None:
            section = None
            fuzzy = False
            previous_msgid = None
            return
        if msgid is None:
            raise ValueError(f"{path}: entry without msgid")
        if msgctxt is None and msgid != "":
            raise ValueError(f"{path}: non-header entry without msgctxt (msgid={msgid!r})")
        if msgctxt is not None:
            if msgctxt in seen_msgctxt:
                raise ValueError(f"{path}: duplicate msgctxt {msgctxt!r}")
            seen_msgctxt.add(msgctxt)
            entries.append(
                PoEntry(
                    msgctxt=msgctxt,
                    msgid=msgid,
                    msgstr=msgstr if msgstr is not None else "",
                    fuzzy=fuzzy,
                    previous_msgid=previous_msgid,
                )
            )
        msgctxt, msgid, msgstr = None, None, None
        fuzzy = False
        previous_msgid = None
        section = None

    prev_was_previous = False
    with path.open(encoding="utf-8") as fh:
        for raw in fh:
            line = raw.rstrip("\n")
            stripped = line.strip()
            if stripped == "":
                flush()
                prev_was_previous = False
                continue
            if stripped.startswith("#"):
                if stripped.startswith("#,"):
                    flags = [f.strip() for f in stripped[2:].split(",")]
                    if "fuzzy" in flags:
                        fuzzy = True
                elif stripped.startswith("#|"):
                    rest = stripped[2:].strip()
                    if rest.startswith("msgid"):
                        prev_was_previous = True
                        arg = rest[len("msgid"):].strip()
                        previous_msgid = (_unquote(arg) if previous_msgid is None
                                          else previous_msgid + _unquote(arg))
                        continue
                prev_was_previous = False
                continue
            if prev_was_previous and stripped.startswith('"'):
                previous_msgid = (previous_msgid or "") + _unquote(stripped)
                continue
            prev_was_previous = False
            if stripped.startswith("msgctxt"):
                # msgctxt starts a new entry only if one is already open
                if msgid is not None or (msgstr is not None):
                    flush()
                section = "msgctxt"
                arg = stripped[len("msgctxt"):].strip()
                msgctxt = _unquote(arg)
            elif stripped.startswith("msgid"):
                if msgid is not None or msgstr is not None:
                    flush()
                section = "msgid"
                msgid = _unquote(stripped[len("msgid"):].strip())
            elif stripped.startswith("msgstr"):
                section = "msgstr"
                msgstr = _unquote(stripped[len("msgstr"):].strip())
            elif stripped.startswith('"'):
                chunk = _unquote(stripped)
                if section == "msgctxt" and msgctxt is not None:
                    msgctxt += chunk
                elif section == "msgid" and msgid is not None:
                    msgid += chunk
                elif section == "msgstr" and msgstr is not None:
                    msgstr += chunk
                else:
                    raise ValueError(f"{path}: continuation outside a section: {line!r}")
            else:
                raise ValueError(f"{path}: cannot parse line: {line!r}")
    flush()
    return entries


def placeholders(text: str) -> list[str]:
    return sorted(PLACEHOLDER_RE.findall(text))


def compile_locale(locale: str, source: dict[str, str]) -> tuple[dict[str, str], list[str]]:
    """Return (compiled catalog, warnings). Raises ValueError on hard errors."""
    po_path = LOCALES_DIR / locale / "messages.po"
    if not po_path.exists():
        raise ValueError(f"missing PO file: {po_path}")
    entries = parse_po(po_path)
    catalog: dict[str, str] = {}
    warnings: list[str] = []
    if locale == "en":
        for e in entries:
            if e.msgctxt is None:
                continue
            if not e.msgid:
                raise ValueError(f"{po_path}: empty msgid for {e.msgctxt!r}")
            if e.fuzzy:
                warnings.append(f"[{locale}] fuzzy source entry omitted: {e.msgctxt}")
                continue
            if not e.msgstr:
                raise ValueError(f"{po_path}: empty msgstr for source {e.msgctxt!r}")
            catalog[e.msgctxt] = e.msgid  # runtime fallback IS the English msgid
        return catalog, warnings
    for e in entries:
        if e.msgctxt is None:
            continue
        src = source.get(e.msgctxt)
        if src is None:
            raise ValueError(f"{po_path}: {e.msgctxt!r} not in en source (remove it)")
        if e.fuzzy:
            continue  # not approved -> English fallback, no warning spam
        if not e.msgstr:
            continue  # sparse target -> English fallback
        if e.msgid != src:
            warnings.append(f"[{locale}] stale entry omitted (source changed): {e.msgctxt}")
            continue
        if placeholders(e.msgstr) != placeholders(e.msgid):
            raise ValueError(
                f"{po_path}: placeholder mismatch in {e.msgctxt!r}: "
                f"msgid {placeholders(e.msgid)} vs msgstr {placeholders(e.msgstr)}"
            )
        catalog[e.msgctxt] = e.msgstr
    return catalog, warnings


def load_source() -> dict[str, str]:
    catalog, _ = compile_locale("en", {})
    return catalog


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--write", action="store_true", help="refresh committed messages.json files")
    ap.add_argument("--check", action="store_true", help="fail if committed JSON is stale")
    ap.add_argument("--locale", default=None, help="only this locale (with --write)")
    args = ap.parse_args()

    source = load_source()
    locales = [args.locale] if args.locale else SUPPORTED_LOCALES
    if args.locale and args.locale not in SUPPORTED_LOCALES:
        print(f"unknown locale: {args.locale}", file=sys.stderr)
        return 2

    failed = False
    for locale in locales:
        try:
            catalog, warnings = compile_locale(locale, source)
        except ValueError as exc:
            print(f"error: {exc}", file=sys.stderr)
            failed = True
            continue
        for w in warnings:
            print(f"warning: {w}", file=sys.stderr)
        out_path = LOCALES_DIR / locale / "messages.json"
        text = json.dumps(catalog, ensure_ascii=False, indent=2, sort_keys=True) + "\n"
        if args.write:
            out_path.write_text(text, encoding="utf-8")
            print(f"wrote {out_path.relative_to(REPO)} ({len(catalog)} entries)")
        elif args.check:
            if not out_path.exists() or out_path.read_text(encoding="utf-8") != text:
                print(f"error: stale {out_path.relative_to(REPO)} (run compile.py --write)",
                      file=sys.stderr)
                failed = True
        else:
            print(f"[{locale}] {len(catalog)} entries (dry run; use --write)")
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
