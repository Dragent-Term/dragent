#!/usr/bin/env python3
"""Find texts used in the desktop source that the English catalogue lacks.

  python3 scripts/i18n/collect.py            # list what is missing
  python3 scripts/i18n/collect.py --append   # add it to en/messages.po, and refresh changed texts
  python3 scripts/i18n/collect.py --export DIR
        # write DIR/<locale>.json: {id: English} for every text without a translation
  python3 scripts/i18n/collect.py --import DIR
        # read DIR/<locale>.done.json: {id: translation} into the locale's PO file
  python3 scripts/i18n/collect.py --correct DIR
        # read DIR/<locale>/fix/*.json: {id or English text: better translation}

Run compile.py --write and check.py afterwards.
"""
from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from compile import LOCALES_DIR, PLACEHOLDER_RE, REPO, SUPPORTED_LOCALES, parse_po  # noqa: E402

CALL = re.compile(
    r'\b(?:translate|translate_fmt|translate_static|\w+_localized)\(\s*'
    r'"([a-z0-9][A-Za-z0-9_\-]*(?:\.[A-Za-z0-9_\-]+)+)",\s*"((?:[^"\\]|\\.)*)"',
    re.S,
)
AREAS = {"chat", "cli", "settings", "terminal", "viewer", "workspace"}
KEY = r'"([a-z][a-z-]*(?:\.[a-z0-9_-]+){2,})"'
TEXT = r'"((?:[^"\\]|\\.)*)"'
# Our own helpers and tables: an id with its English right after it.
PAIR = re.compile(KEY + r",\s*" + TEXT + r"(?!\s*=>)", re.S)
# if one { "id" } else { "id" }, if one { "English" } else { "English" }
EITHER = r"if [^{}\"]+\{\s*%s\s*\}\s*else\s*\{\s*%s\s*\}"
CHOICE = re.compile(EITHER % (KEY, KEY) + r",\s*" + EITHER % (TEXT, TEXT), re.S)
# "English" => "id"
TABLE = re.compile(TEXT + r"\s*=>\s*" + KEY)
CONST = re.compile(r"\bconst (\w+): &(?:'static )?str =\s*" + KEY)
NAMED = re.compile(r"\b\w+\(\s*(?:\w+::)*([A-Z][A-Z0-9_]+),\s*" + TEXT, re.S)
ESCAPE = re.compile(r'\\(\n\s*|u\{([0-9a-fA-F]+)\}|.)', re.S)


def unescape(text: str) -> str:
    """Read a Rust string literal's body."""

    def one(match: re.Match) -> str:
        if match[2]:
            return chr(int(match[2], 16))
        if match[1].startswith("\n"):
            return ""
        return {"n": "\n", "t": "\t", "r": "\r", "0": "\0"}.get(match[1], match[1])

    return ESCAPE.sub(one, text)


def quote(text: str) -> str:
    body = text.replace("\\", "\\\\").replace('"', '\\"')
    return '"' + body.replace("\n", "\\n").replace("\t", "\\t") + '"'


def po(locale: str) -> Path:
    return LOCALES_DIR / locale / "messages.po"


def entries(locale: str) -> dict:
    return {e.msgctxt: e for e in parse_po(po(locale)) if e.msgctxt}


def used_in(source: str, consts: dict[str, str]):
    """Every (id, English literal) of a file, however it is written."""
    yield from ((m[1], m[2]) for m in CALL.finditer(source) if not m[1].startswith("test."))
    for m in PAIR.finditer(source):
        if m[1].split(".")[0] in AREAS and m[2] and not re.fullmatch(KEY, f'"{m[2]}"'):
            yield m[1], m[2]
    for m in CHOICE.finditer(source):
        yield m[1], m[3]
        yield m[2], m[4]
    for m in TABLE.finditer(source):
        # Tables from a field's name aren't from English.
        if m[2].startswith("settings.keyboard."):
            yield m[2], m[1]
    for m in NAMED.finditer(source):
        if m[1] in consts:
            yield consts[m[1]], m[2]


def in_source() -> dict[str, tuple[str, str]]:
    found: dict[str, tuple[str, str]] = {}
    clashes = []
    sources = [p for p in sorted((REPO / "dragent").rglob("*.rs")) if "target" not in p.parts]
    sources = [(path, path.read_text(encoding="utf-8")) for path in sources]
    consts = {m[1]: m[2] for _, source in sources for m in CONST.finditer(source)}
    for path, source in sources:
        for key, literal in used_in(source, consts):
            text = unescape(literal)
            where = str(path.relative_to(REPO))
            before = found.setdefault(key, (text, where))
            if before[0] != text:
                clashes.append(f"{key}: {before[0]!r} ({before[1]}) and {text!r} ({where})")
    if clashes:
        sys.exit("one id, two texts:\n" + "\n".join(clashes))
    return found


def append(path: Path, blocks: list[str]) -> None:
    text = path.read_text(encoding="utf-8").rstrip("\n")
    path.write_text(text + "\n\n" + "\n\n".join(blocks) + "\n", encoding="utf-8")


def refresh(changed: dict[str, str]) -> None:
    """Give changed ids their new English everywhere.

    A translation stays when only the names in braces changed; any other goes, to be redone.
    """
    for locale in SUPPORTED_LOCALES:
        have, out = entries(locale), []
        for block in po(locale).read_text(encoding="utf-8").rstrip("\n").split("\n\n"):
            key = re.search(r'^msgctxt "(.*)"$', block, re.M)
            if not key or key[1] not in changed:
                out.append(block)
                continue
            old, new = have[key[1]], changed[key[1]]
            names = dict(zip(PLACEHOLDER_RE.findall(old.msgid), PLACEHOLDER_RE.findall(new)))

            def renamed(text: str) -> str:
                return PLACEHOLDER_RE.sub(lambda m: names.get(m[0], m[0]), text)

            if locale == "en":
                text = new
            elif renamed(old.msgid) == new:
                text = renamed(old.msgstr)
            else:
                continue
            head = block[: key.start()]
            out.append(f'{head}{key[0]}\nmsgid {quote(new)}\nmsgstr {quote(text)}')
        po(locale).write_text("\n\n".join(out) + "\n", encoding="utf-8")


def correct(source: Path) -> None:
    """Replace translations by what a reviewer wrote, for an id or for every text that reads so."""
    for locale in SUPPORTED_LOCALES[1:]:
        fixes: dict[str, str] = {}
        for path in sorted((source / locale / "fix").glob("*.json")):
            fixes.update(json.loads(path.read_text(encoding="utf-8")))
        if not fixes:
            continue
        have, out, bad, used = entries(locale), [], [], set()
        count = 0
        for block in po(locale).read_text(encoding="utf-8").rstrip("\n").split("\n\n"):
            key = re.search(r'^msgctxt "(.*)"$', block, re.M)
            held = have.get(key[1]) if key else None
            name = next((n for n in (key[1], held.msgid) if n in fixes), None) if held else None
            if name is None:
                out.append(block)
                continue
            used.add(name)
            text = fixes[name]
            same = sorted(PLACEHOLDER_RE.findall(held.msgid)) == sorted(PLACEHOLDER_RE.findall(text))
            if not text.strip() or not same or text.count("\n") != held.msgid.count("\n"):
                bad.append(name)
                out.append(block)
                continue
            count += text != held.msgstr
            head = block[: key.start()]
            out.append(f"{head}{key[0]}\nmsgid {quote(held.msgid)}\nmsgstr {quote(text)}")
        po(locale).write_text("\n\n".join(out) + "\n", encoding="utf-8")
        print(f"{locale}: {count} corrected, refused {bad}, not found {len(set(fixes) - used)}")


def main() -> None:
    args = argparse.ArgumentParser()
    args.add_argument("--append", action="store_true")
    args.add_argument("--export", type=Path)
    args.add_argument("--import", dest="load", type=Path)
    args.add_argument("--correct", type=Path)
    opts = args.parse_args()
    english = entries("en")

    if opts.export:
        opts.export.mkdir(parents=True, exist_ok=True)
        for locale in SUPPORTED_LOCALES[1:]:
            have = entries(locale)
            left = {
                key: e.msgid
                for key, e in english.items()
                if key not in have or not have[key].msgstr or have[key].msgid != e.msgid
            }
            out = opts.export / f"{locale}.json"
            out.write_text(json.dumps(left, ensure_ascii=False, indent=0), encoding="utf-8")
            print(locale, len(left))
        return

    if opts.correct:
        correct(opts.correct)
        return

    if opts.load:
        for locale in SUPPORTED_LOCALES[1:]:
            source = opts.load / f"{locale}.done.json"
            if not source.exists():
                continue
            have, blocks, bad = entries(locale), [], []
            for key, text in json.loads(source.read_text(encoding="utf-8")).items():
                if key not in english or key in have or not text:
                    continue
                msgid = english[key].msgid
                if sorted(PLACEHOLDER_RE.findall(msgid)) != sorted(PLACEHOLDER_RE.findall(text)):
                    bad.append(key)
                    continue
                blocks.append(
                    f'msgctxt "{key}"\nmsgid {quote(msgid)}\nmsgstr {quote(text)}'
                )
            if blocks:
                append(po(locale), blocks)
            print(f"{locale}: added {len(blocks)}, wrong placeholders {bad}")
        return

    found = in_source()
    missing = {k: v for k, v in found.items() if k not in english}
    changed = [k for k, v in found.items() if k in english and english[k].msgid != v[0]]
    print(f"{len(missing)} missing, {len(changed)} with another English text in the catalogue")
    for key in changed:
        print(f"  {key}: catalogue {english[key].msgid!r}, source {found[key][0]!r}")
    if opts.append and changed:
        refresh({key: found[key][0] for key in changed})
    if opts.append and missing:
        append(
            po("en"),
            [
                f'#: {where}\nmsgctxt "{key}"\nmsgid {quote(text)}\nmsgstr {quote(text)}'
                for key, (text, where) in sorted(missing.items())
            ],
        )


if __name__ == "__main__":
    main()
