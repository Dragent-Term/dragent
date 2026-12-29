#!/usr/bin/env python3
"""CI gate for the i18n contract (stdlib only; no pip packages needed).

Fails on:
  - PO parse errors, duplicate msgctxt, empty source msgid/msgstr,
  - placeholder mismatch between msgid and msgstr,
  - target entries whose msgid is missing from the en source,
  - locale-list drift between packages/i18n/locales.ts, compile.py,
    dragent/app/src/i18n.rs, server/internal/i18n/i18n.go, and PO dirs,
  - proof/example t("id") references missing from the en source,
  - stale committed messages.json (compile.py --check).

Warns only (by design — fallback to English) on untranslated entries.

Usage: python3 scripts/i18n/check.py
"""
from __future__ import annotations

import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from compile import (  # noqa: E402
    LOCALES_DIR,
    REPO,
    SUPPORTED_LOCALES,
    compile_locale,
    load_source,
    parse_po,
)

I18N_TS = REPO / "packages" / "i18n" / "locales.ts"
LINGUI_STUB = REPO / "packages" / "i18n" / "lingui.config.ts"
RUST_I18N = REPO / "dragent" / "app" / "src" / "i18n.rs"
GO_I18N = REPO / "server" / "internal" / "i18n" / "i18n.go"

# Proof/example files allowed to reference catalog IDs. New catalog consumers
# add their proof file here so the gate covers their IDs too.
PROOF_FILES = [
    REPO / "mobile" / "src" / "i18n" / "proof.ts",
    REPO / "marketing" / "src" / "i18n" / "proof.ts",
    REPO / "auth-portal" / "src" / "i18n" / "proof.ts",
]

T_CALL_RE = re.compile(r"""\bt\(\s*["']([^"']+)["']""")
LOCALES_TS_RE = re.compile(r'"([a-zA-Z]+(?:-[A-Za-z]+)?)"')


def fail(errors: list[str], msg: str) -> None:
    errors.append(msg)
    print(f"error: {msg}", file=sys.stderr)


def check_locale_list(errors: list[str]) -> None:
    expected = SUPPORTED_LOCALES
    # 1. PO dirs present for every locale.
    for locale in expected:
        if not (LOCALES_DIR / locale / "messages.po").exists():
            fail(errors, f"missing PO dir for locale {locale}")
    # 2. locales.ts SUPPORTED_LOCALES matches (order-sensitive).
    m = re.search(r"SUPPORTED_LOCALES\s*=\s*\[(.*?)\]", I18N_TS.read_text(encoding="utf-8"), re.S)
    if not m:
        fail(errors, "SUPPORTED_LOCALES not found in packages/i18n/locales.ts")
    else:
        in_ts = LOCALES_TS_RE.findall(m.group(1))
        if in_ts != expected:
            fail(errors, f"locales.ts drift: {in_ts} != {expected}")
    # 3. lingui stub lists the same set (order-insensitive).
    stub = LINGUI_STUB.read_text(encoding="utf-8")
    missing = [loc for loc in expected if f'"{loc}"' not in stub]
    if missing:
        fail(errors, f"lingui.config.ts missing locales: {missing}")
    # 4. Rust mirror.
    if RUST_I18N.exists():
        rust = RUST_I18N.read_text(encoding="utf-8")
        missing = [loc for loc in expected if f'"{loc}"' not in rust]
        if missing:
            fail(errors, f"dragent/app/src/i18n.rs missing locales: {missing}")
    else:
        fail(errors, "dragent/app/src/i18n.rs missing")
    # 5. Go mirror.
    if GO_I18N.exists():
        go = GO_I18N.read_text(encoding="utf-8")
        missing = [loc for loc in expected if f'"{loc}"' not in go]
        if missing:
            fail(errors, f"server/internal/i18n/i18n.go missing locales: {missing}")
    else:
        fail(errors, "server/internal/i18n/i18n.go missing")


def check_source(errors: list[str], source: dict[str, str]) -> None:
    entries = parse_po(LOCALES_DIR / "en" / "messages.po")
    ids = [e.msgctxt for e in entries if e.msgctxt is not None]
    if len(ids) != len(set(ids)):
        fail(errors, "duplicate msgctxt in en/messages.po")
    for e in entries:
        if e.msgctxt is None:
            continue
        if not e.msgid:
            fail(errors, f"empty msgid for {e.msgctxt}")
        if not e.msgstr:
            fail(errors, f"empty msgstr for source {e.msgctxt} (en msgstr must equal msgid)")
    if not ids:
        fail(errors, "en/messages.po has no entries")


# The transcript header splits "Dragent · <status>" via strip_prefix at render
# time (agent_transcript.rs). Every locale's working* msgstr must therefore
# keep the "Dragent · " brand prefix first — a reordered translation would
# silently break the header layout, so fail loudly instead.
BRAND_PREFIX_IDS = (
    "terminal.agent_transcript.working",
    "terminal.agent_transcript.working-with-note",
)


def check_brand_prefix(errors: list[str], source: dict[str, str]) -> None:
    for locale in SUPPORTED_LOCALES:
        path = LOCALES_DIR / locale / "messages.po"
        try:
            catalog = {e.msgctxt: e.msgstr for e in parse_po(path) if e.msgctxt}
        except ValueError as exc:
            fail(errors, f"{path.relative_to(REPO)}: {exc}")
            continue
        for msgctxt in BRAND_PREFIX_IDS:
            msgstr = catalog.get(msgctxt, source.get(msgctxt, ""))
            if msgstr and not msgstr.startswith("Dragent · "):
                fail(errors, f"[{locale}] {msgctxt}: must start with 'Dragent · ' (render splits on it)")


def check_proof_ids(errors: list[str], source: dict[str, str]) -> None:
    for path in PROOF_FILES:
        if not path.exists():
            fail(errors, f"proof file missing: {path.relative_to(REPO)}")
            continue
        for found in T_CALL_RE.findall(path.read_text(encoding="utf-8")):
            if found not in source:
                fail(errors, f"{path.relative_to(REPO)}: t({found!r}) not in en source")


def check_compiled_fresh(errors: list[str], source: dict[str, str]) -> None:
    import io
    from contextlib import redirect_stderr

    for locale in SUPPORTED_LOCALES:
        try:
            buf = io.StringIO()
            with redirect_stderr(buf):
                compile_locale(locale, source)
        except ValueError as exc:
            fail(errors, str(exc))


def main() -> int:
    errors: list[str] = []
    try:
        source = load_source()
    except ValueError as exc:
        fail(errors, str(exc))
        return 1
    check_locale_list(errors)
    check_source(errors, source)
    check_brand_prefix(errors, source)
    check_proof_ids(errors, source)
    check_compiled_fresh(errors, source)

    # Freshness of committed JSON (same as compile.py --check, surfaced here).
    import subprocess

    proc = subprocess.run(
        [sys.executable, str(REPO / "scripts" / "i18n" / "compile.py"), "--check"],
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        fail(errors, f"committed messages.json stale:\n{proc.stdout}{proc.stderr}")
    if errors:
        print(f"i18n check: {len(errors)} error(s)", file=sys.stderr)
        return 1
    print(f"i18n check: ok ({len(source)} source entries, "
          f"{len(SUPPORTED_LOCALES)} locales, untranslated entries fall back to en)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
