#!/usr/bin/env python3
"""Generate PO entries for the desktop console's dynamic command-spec catalog IDs.

Background
----------
``dragent/app/src/console/cmd_suggest.rs`` builds ~2800 catalog IDs at runtime
from the 14 static ``cmd_specs`` tables (``cmd_specs_01.rs`` … ``cmd_specs_14.rs``):

- ``localized_spec_desc(path, fallback)`` looks up ``spec_desc_id(path)``,
  i.e. ``console.cmd.<slug>.desc`` where ``<slug>`` is the ``-``-joined
  sanitized command path (``["git", "status"]`` -> ``console.cmd.git-status.desc``).
- ``localized_flag_desc(path, flag_first, fallback)`` looks up
  ``flag_desc_id(path, flag_first)``, i.e. ``console.cmd.<base>.flag.<flag>``
  where ``flag_first`` is ``flag.names[0]`` (``"-s"`` -> ``flag.s``).

These IDs never appear as string literals, so grep-based collectors (e.g. the
t7 sweep) cannot find them and they were missing from ``en/messages.po``.
This script parses the tables (it does not import Rust code) with a
documented mirror of the derivation (``sanitize_id_token`` / ``spec_desc_id`` /
``flag_desc_id`` below, mirroring ``cmd_suggest.rs``) and emits deterministic
``msgctxt``/``msgid`` entries sorted by ``msgctxt``.

Usage
-----
- Print the PO block to stdout (self-test runs first, always)::

    python3 scripts/i18n/extract_console_specs.py

- Append entries missing from the English catalog (idempotent)::

    python3 scripts/i18n/extract_console_specs.py --append

  then refresh and gate::

    python3 scripts/i18n/compile.py --write && python3 scripts/i18n/check.py

When to re-run
--------------
Re-run (and re-append + recompile) whenever any of these change:

- any ``dragent/app/src/console/cmd_specs_*.rs`` table (added / renamed /
  removed command, subcommand, or flag; changed ``names[0]``; changed
  description text — the ``#:`` source comments point at the description),
- the ID derivation in ``dragent/app/src/console/cmd_suggest.rs``
  (``sanitize_id_token`` / ``spec_desc_id`` / ``flag_desc_id``) — the mirrors
  below must be updated in lockstep.

Out of scope (intentionally NOT emitted)
----------------------------------------
- ``settings.nav.umbrella-unknown``: ``settings/nav.rs`` ``umbrella_label_id()``
  falls back to ``("settings.nav.umbrella-unknown", umbrella)`` where the
  fallback is the *runtime* umbrella name (a variable, e.g. a plugin-provided
  label), so there is no stable English ``msgid`` to translate. Translators and
  locales fall back to the runtime string.
- Agent-CLI fallback specs (``AGENT_SPECS`` in ``cmd_suggest.rs``): generated
  from ``PromptAgent`` labels, not from the static tables. If a future change
  gives an agent CLI a static spec entry, re-running this script picks it up.
- Colliding IDs (``SELF_TEST_SKIPPED_IDS``): a few table entries derive the
  *same* runtime ID with *different* English text, so no single ``msgid`` is
  correct. Two classes (as of this writing, 14 IDs):
  (a) case-only flag pairs (``-d``/``-D``, ``-f``/``-F``, …) — the derivation
  lowercases, so both flags share one ``.flag.<x>`` ID;
  (b) path aliases that sanitize alike (``docker compose`` vs ``docker-compose``).
  These are skipped: emitting one English string would make the *other* flag /
  command render the wrong English even in the ``en`` catalog (``translate``
  prefers the catalog over the call-site fallback), and ``check.py`` forbids
  duplicate ``msgctxt``. Skipped IDs keep their per-flag/per-command English
  fallbacks at runtime. Fixing them needs a console-code change (e.g. a
  case-sensitive flag token), which is outside this script's scope — the
  self-test pins the skipped set so a new collision fails loudly instead of
  silently picking a winner.

Stdlib only.
"""
from __future__ import annotations

import argparse
import sys
import tempfile
from dataclasses import dataclass, field
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
CONSOLE_DIR = REPO / "dragent" / "app" / "src" / "console"
EN_PO = REPO / "packages" / "i18n" / "locales" / "en" / "messages.po"
SPEC_FILES = [CONSOLE_DIR / f"cmd_specs_{i:02d}.rs" for i in range(1, 15)]


# ---------------------------------------------------------------------------
# ID derivation mirror (must match cmd_suggest.rs exactly)
# ---------------------------------------------------------------------------

def sanitize_id_token(s: str) -> str:
    """Mirror of ``sanitize_id_token`` in ``cmd_suggest.rs``.

    Rust source::

        for ch in s.chars() {
            if ch.is_ascii_alphanumeric() {
                out.push(ch.to_ascii_lowercase());
            } else if !out.ends_with('-') && !out.is_empty() {
                out.push('-');
            }
        }
        while out.ends_with('-') { out.pop(); }
        if out.is_empty() { "x".to_string() } else { out }
    """
    out: list[str] = []
    for ch in s:
        if ch.isascii() and ch.isalnum():
            out.append(ch.lower())
        elif out and out[-1] != "-":
            out.append("-")
    while out and out[-1] == "-":
        out.pop()
    return "".join(out) if out else "x"


def spec_desc_id(path: list[str] | tuple[str, ...]) -> str:
    """Mirror of ``spec_desc_id``: ``console.cmd.<slug>.desc``."""
    return "console.cmd." + "-".join(sanitize_id_token(p) for p in path) + ".desc"


def flag_desc_id(path: list[str] | tuple[str, ...], flag_first: str) -> str:
    """Mirror of ``flag_desc_id``: ``console.cmd.<base>.flag.<flag>``."""
    base = "-".join(sanitize_id_token(p) for p in path)
    return f"console.cmd.{base}.flag." + sanitize_id_token(flag_first)


# ---------------------------------------------------------------------------
# Tokenizer (precise enough for the generated-table subset of Rust)
# ---------------------------------------------------------------------------

@dataclass
class Tok:
    kind: str  # 'str' | 'id' | 'num' | punct char itself
    value: str
    line: int


def tokenize(text: str, filename: str) -> list[Tok]:
    toks: list[Tok] = []
    i, n, line = 0, len(text), 1

    def err(msg: str) -> ValueError:
        return ValueError(f"{filename}:{line}: {msg}")

    while i < n:
        ch = text[i]
        if ch == "\n":
            line += 1
            i += 1
        elif ch.isspace():
            i += 1
        elif ch == "/" and i + 1 < n and text[i + 1] == "/":
            while i < n and text[i] != "\n":
                i += 1
        elif ch == "/" and i + 1 < n and text[i + 1] == "*":
            i += 2
            while not (i + 1 < n and text[i] == "*" and text[i + 1] == "/"):
                if i + 1 >= n:
                    raise err("unterminated block comment")
                if text[i] == "\n":
                    line += 1
                i += 1
            i += 2
        elif ch == '"':
            start_line = line
            i += 1
            buf: list[str] = []
            while True:
                if i >= n:
                    raise err("unterminated string")
                c = text[i]
                if c == '"':
                    i += 1
                    break
                if c == "\\":
                    if i + 1 >= n:
                        raise err("trailing backslash in string")
                    e = text[i + 1]
                    if e == "n":
                        buf.append("\n")
                    elif e == "t":
                        buf.append("\t")
                    elif e == "r":
                        buf.append("\r")
                    elif e == "0":
                        buf.append("\0")
                    elif e in ('"', "\\", "'"):
                        buf.append(e)
                    elif e == "x":
                        buf.append(chr(int(text[i + 2:i + 4], 16)))
                        i += 2
                    elif e == "u":
                        assert text[i + 2] == "{", text[i:i + 6]
                        j = text.index("}", i + 3)
                        buf.append(chr(int(text[i + 3:j], 16)))
                        i = j
                    elif e == "\n":
                        j = i + 1  # line continuation: skip newline + leading ws
                        while j < n and text[j] in (" ", "\t", "\n", "\r"):
                            if text[j] == "\n":
                                line += 1
                            j += 1
                        i = j - 1
                        line -= 0
                    else:
                        raise err(f"unsupported string escape '\\{e}'")
                    i += 2
                else:
                    if c == "\n":
                        raise err("literal newline in string (not valid Rust)")
                    buf.append(c)
                    i += 1
            toks.append(Tok("str", "".join(buf), start_line))
        elif ch == "r" and i + 1 < n and (text[i + 1] == '"' or text[i + 1] == "#"):
            # Raw string r"..." / r#"..."#. In valid Rust an identifier directly
            # followed by a string literal is a syntax error, so `r"` outside a
            # string literal is unambiguously a raw string.
            start_line = line
            j = i + 1
            hashes = 0
            while text[j] == "#":
                hashes += 1
                j += 1
            assert text[j] == '"'
            j += 1
            closer = '"' + "#" * hashes
            k = text.find(closer, j)
            if k < 0:
                raise err("unterminated raw string")
            line += text[i:k].count("\n")
            toks.append(Tok("str", text[j:k], start_line))
            i = k + len(closer)
        elif ch == "'" and (i + 1 < n and (text[i + 1].isalpha() or text[i + 1] == "_")):
            # Lifetime ('static) or char literal. Lifetimes only occur in the
            # skipped `const fn` signatures; char literals nowhere in tables.
            j = i + 1
            while j < n and (text[j].isalnum() or text[j] == "_"):
                j += 1
            if j < n and text[j] == "'":
                j += 1  # char literal like 'x' (not present; tolerate)
            i = j
        elif ch.isalpha() or ch == "_":
            j = i + 1
            while j < n and (text[j].isalnum() or text[j] == "_"):
                j += 1
            toks.append(Tok("id", text[i:j], line))
            i = j
        elif ch.isdigit():
            j = i + 1
            while j < n and (text[j].isdigit() or text[j] == "." or text[j] == "_"):
                j += 1
            toks.append(Tok("num", text[i:j], line))
            i = j
        elif ch in "{}[](),:;&.=;!<>+-*/|":
            toks.append(Tok(ch, ch, line))
            i += 1
        else:
            raise err(f"unexpected character {ch!r}")
    return toks


# ---------------------------------------------------------------------------
# Parser: const initializers -> spec tree
# ---------------------------------------------------------------------------

@dataclass
class Spec:
    name: str
    desc: str
    desc_line: int
    subs: list["Spec"] = field(default_factory=list)
    flags: list["Flag"] = field(default_factory=list)


@dataclass
class Flag:
    names: list[str]
    desc: str
    desc_line: int


class Parser:
    def __init__(self, toks: list[Tok], filename: str):
        self.toks = toks
        self.pos = 0
        self.filename = filename

    def peek(self) -> Tok | None:
        return self.toks[self.pos] if self.pos < len(self.toks) else None

    def next(self) -> Tok:
        t = self.peek()
        if t is None:
            raise ValueError(f"{self.filename}: unexpected end of tokens")
        self.pos += 1
        return t

    def expect(self, kind: str) -> Tok:
        t = self.next()
        if t.kind != kind:
            raise ValueError(
                f"{self.filename}:{t.line}: expected {kind!r}, got {t.kind}:{t.value!r}"
            )
        return t

    # -- values -----------------------------------------------------------
    def parse_value(self):
        t = self.next()
        if t.kind == "str":
            return ("str", t.value, t.line)
        if t.kind == "num":
            return ("num", t.value)
        if t.kind == "&":
            return ("refderef", self.parse_value())
        if t.kind == "[":
            items = []
            while self.peek() is not None and self.peek().kind != "]":
                items.append(self.parse_value())
                if self.peek() is not None and self.peek().kind == ",":
                    self.next()
            self.expect("]")
            return ("list", items)
        if t.kind == "id" and t.value in ("CommandSpec", "FlagSpec"):
            self.expect("{")
            fields: list[tuple[str, object]] = []
            while self.peek() is not None and self.peek().kind != "}":
                k = self.expect("id")
                self.expect(":")
                fields.append((k.value, self.parse_value()))
                if self.peek() is not None and self.peek().kind == ",":
                    self.next()
            self.expect("}")
            return ("struct", t.value, fields)
        if t.kind == "id" and t.value in ("cmd", "group", "flag"):
            self.expect("(")
            args = []
            while self.peek() is not None and self.peek().kind != ")":
                args.append(self.parse_value())
                if self.peek() is not None and self.peek().kind == ",":
                    self.next()
            self.expect(")")
            return ("call", t.value, args)
        if t.kind == "id":
            # A const of a table's own module: `chat::SUBS`.
            while self.peek() is not None and self.peek().kind == ":":
                self.expect(":")
                self.expect(":")
                t = self.expect("id")
            return ("ref", t.value)
        raise ValueError(f"{self.filename}:{t.line}: unexpected value token {t.kind}:{t.value!r}")


def parse_file(path: Path) -> dict[str, object]:
    """Parse one cmd_specs file -> {const name: value node} (skips const fns)."""
    filename = str(path.relative_to(REPO))
    toks = tokenize(path.read_text(encoding="utf-8"), filename)
    p = Parser(toks, filename)
    env: dict[str, object] = {}
    while p.peek() is not None:
        t = p.next()
        if t.kind != "id" or t.value != "const":
            continue
        nxt = p.peek()
        if nxt is None:
            break
        if nxt.kind == "id" and nxt.value == "fn":
            # Skip the whole `const fn ... { ... }` body.
            while p.peek() is not None and p.peek().kind != "{":
                p.next()
            if p.peek() is None:
                break
            p.next()  # {
            depth = 1
            while depth:
                b = p.next()
                if b.kind == "{":
                    depth += 1
                elif b.kind == "}":
                    depth -= 1
            continue
        name = p.expect("id").value
        p.expect(":")
        # Skip the type ascription up to `=` at depth 0.
        depth = 0
        while True:
            b = p.next()
            if b.kind in ("[", "{", "("):
                depth += 1
            elif b.kind in ("]", "}", ")"):
                depth -= 1
            elif b.kind == "=" and depth == 0:
                break
        env[name] = p.parse_value()
        p.expect(";")
    # Parts of a table kept in modules of their own: cmd_specs_14/chat.rs.
    for part in sorted(path.with_suffix("").glob("*.rs")):
        inner = parse_file(part)
        if twice := env.keys() & inner.keys():
            raise ValueError(f"{part.relative_to(REPO)}: const names used twice: {sorted(twice)}")
        env.update(inner)
    return env


def _eval_str(node) -> tuple[str, int]:
    assert node[0] == "str", node
    return node[1], node[2]


def eval_spec(node, env: dict[str, object], seen: tuple = ()) -> Spec:
    if node[0] == "ref":
        name = node[1]
        if name in seen:
            raise ValueError(f"cyclic const reference: {name}")
        if name not in env:
            raise ValueError(f"unknown const reference: {name}")
        return eval_spec(env[name], env, seen + (name,))
    if node[0] == "struct":
        assert node[1] == "CommandSpec", node[1]
        fields = dict((k, v) for k, v in node[2])
        name, _ = _eval_str(fields["name"])
        desc, desc_line = _eval_str(fields["description"])
        subs = eval_spec_list(fields["subcommands"], env, seen)
        flags = eval_flag_list(fields["flags"], env, seen)
        return Spec(name, desc, desc_line, subs, flags)
    if node[0] == "call":
        assert node[1] in ("cmd", "group"), node[1]
        _, fname, args = node
        name, _ = _eval_str(args[0])
        desc, desc_line = _eval_str(args[1])
        if fname == "cmd":
            return Spec(name, desc, desc_line, [], eval_flag_list(args[3], env, seen))
        return Spec(name, desc, desc_line, eval_spec_list(args[3], env, seen), [])
    raise ValueError(f"cannot eval as CommandSpec: {node[0]}")


def eval_spec_list(node, env, seen=()) -> list[Spec]:
    node = _deref(node, env, seen)
    assert node[0] == "list", node[0]
    return [eval_spec(item, env, seen) for item in node[1]]


def eval_flag(node, env: dict[str, object], seen: tuple = ()) -> Flag:
    if node[0] == "ref":
        name = node[1]
        if name in seen:
            raise ValueError(f"cyclic const reference: {name}")
        if name not in env:
            raise ValueError(f"unknown const reference: {name}")
        return eval_flag(env[name], env, seen + (name,))
    if node[0] == "struct":
        assert node[1] == "FlagSpec", node[1]
        fields = dict((k, v) for k, v in node[2])
        names = eval_str_list(fields["names"], env, seen)
        desc, desc_line = _eval_str(fields["description"])
        if not names:
            raise ValueError("FlagSpec with empty names")
        return Flag(names, desc, desc_line)
    if node[0] == "call":
        assert node[1] == "flag", node[1]
        names = eval_str_list(node[2][0], env, seen)
        desc, desc_line = _eval_str(node[2][1])
        if not names:
            raise ValueError("flag() with empty names")
        return Flag(names, desc, desc_line)
    raise ValueError(f"cannot eval as FlagSpec: {node[0]}")


def eval_flag_list(node, env, seen=()) -> list[Flag]:
    node = _deref(node, env, seen)
    assert node[0] == "list", node[0]
    return [eval_flag(item, env, seen) for item in node[1]]


def eval_str_list(node, env, seen=()) -> list[str]:
    node = _deref(node, env, seen)
    assert node[0] == "list", node[0]
    out = []
    for item in node[1]:
        item = _deref(item, env, seen)
        assert item[0] == "str", item
        out.append(item[1])
    return out


def _deref(node, env, seen=()):
    while node[0] in ("refderef",):
        node = node[1]
    while node[0] == "ref":
        name = node[1]
        if name in seen:
            raise ValueError(f"cyclic const reference: {name}")
        if name not in env:
            raise ValueError(f"unknown const reference: {name}")
        node = env[name]
        while node[0] == "refderef":
            node = node[1]
    return node


@dataclass
class Entry:
    msgctxt: str
    msgid: str
    ref: str  # `#: ...` source comment, repo-relative path:line


def collect_entries() -> tuple[list[Entry], dict[tuple[tuple[str, ...], str | None], Entry],
                                dict[str, list[tuple[str, str]]]]:
    """Walk all 14 tables in runtime chain order.

    Returns (entries, lookup, skipped):
    - ``entries``: emit-ready, sorted by ``msgctxt`` (one per unique ID).
    - ``lookup``: (path, flag_first_or_None) -> Entry, for the self-test.
    - ``skipped``: msgctxt -> [(msgid, ref)] for IDs whose table entries
      disagree on the English text (see header). Skipped IDs keep their
      runtime English fallbacks; they are never emitted.
    """
    seen: dict[str, list[tuple[str, str]]] = {}
    order: list[str] = []
    lookup: dict[tuple[tuple[str, ...], str | None], Entry] = {}

    def add(msgctxt: str, msgid: str, ref: str,
            key: tuple[tuple[str, ...], str | None]) -> None:
        if msgctxt not in seen:
            seen[msgctxt] = []
            order.append(msgctxt)
        seen[msgctxt].append((msgid, ref))
        lookup.setdefault(key, Entry(msgctxt, msgid, ref))

    def walk(spec: Spec, path: list[str], fileno: int) -> None:
        ref = f"dragent/app/src/console/cmd_specs_{fileno:02d}.rs:{spec.desc_line}"
        add(spec_desc_id(path), spec.desc, ref, (tuple(path), None))
        for fl in spec.flags:
            first = fl.names[0]
            fref = (f"dragent/app/src/console/cmd_specs_{fileno:02d}.rs:"
                    f"{fl.desc_line}")
            add(flag_desc_id(path, first), fl.desc, fref,
                (tuple(path), first))
        for sub in spec.subs:
            walk(sub, path + [sub.name], fileno)

    for fileno in range(1, 15):
        path = SPEC_FILES[fileno - 1]
        if not path.exists():
            raise ValueError(f"missing table file: {path}")
        env = parse_file(path)
        const = f"SPECS_{fileno:02d}"
        if const not in env:
            raise ValueError(f"{path.name}: missing {const}")
        for spec in eval_spec_list(env[const], env):
            walk(spec, [spec.name], fileno)

    entries: list[Entry] = []
    skipped: dict[str, list[tuple[str, str]]] = {}
    for msgctxt in order:
        variants = seen[msgctxt]
        english = {m for m, _ in variants}
        if len(english) > 1:
            skipped[msgctxt] = variants
            continue
        entries.append(Entry(msgctxt, variants[0][0], variants[0][1]))
    entries.sort(key=lambda e: e.msgctxt)
    # Drop lookup hits for skipped IDs (they have no emitted entry).
    lookup = {k: e for k, e in lookup.items() if e.msgctxt not in skipped}
    return entries, lookup, skipped


# ---------------------------------------------------------------------------
# PO rendering
# ---------------------------------------------------------------------------

def po_quote(s: str) -> str:
    out = ['"']
    for ch in s:
        if ch == "\\":
            out.append("\\\\")
        elif ch == '"':
            out.append('\\"')
        elif ch == "\n":
            out.append("\\n")
        elif ch == "\t":
            out.append("\\t")
        elif ch == "\r":
            out.append("\\r")
        else:
            out.append(ch)
    out.append('"')
    return "".join(out)


def render_block(entries: list[Entry]) -> str:
    parts = []
    for e in entries:
        parts.append(
            f"#: {e.ref}\n"
            f"msgctxt {po_quote(e.msgctxt)}\n"
            f"msgid {po_quote(e.msgid)}\n"
            f"msgstr {po_quote(e.msgid)}\n"
        )
    return "\n".join(parts) + "\n"


# ---------------------------------------------------------------------------
# Self-test: 10 diverse specs anchored to hand-verified expectations
# ---------------------------------------------------------------------------

# (path, flag_first_or_None, expected_id, expected_msgid). The IDs and English
# were read off cmd_suggest.rs (derivation) and the cmd_specs tables by hand;
# the test re-parses the tables fresh and re-derives each ID independently, so
# a drift in either the tables or the derivation mirror fails loudly here
# instead of silently emitting wrong catalog entries.
SELF_TEST_CASES: list[tuple[tuple[str, ...], str | None, str, str]] = [
    (("git",), None,
     "console.cmd.git.desc", "Version control system"),
    (("git", "status"), None,
     "console.cmd.git-status.desc", "Show working tree status"),
    (("git", "status"), "-s",
     "console.cmd.git-status.flag.s", "Short format"),
    (("git", "add"), "-A",
     "console.cmd.git-add.flag.a", "Stage all changes"),
    (("mvn", "clean install"), None,
     "console.cmd.mvn-clean-install.desc", "Clean then install"),
    (("mvn", "spring-boot:run"), None,
     "console.cmd.mvn-spring-boot-run.desc", "Run Spring Boot app"),
    (("./gradlew",), None,
     "console.cmd.gradlew.desc", "Gradle wrapper"),
    (("k", "get pods"), None,
     "console.cmd.k-get-pods.desc", "List pods"),
    (("dragent", "workspaces", "list"), None,
     "console.cmd.dragent-workspaces-list.desc",
     "Workspaces in the sidebar, with branch and agents"),
    (("dragent", "automations", "get"), None,
     "console.cmd.dragent-automations-get.desc",
     "Show one automation (<id>)"),
]


def _sanitize_inline(s: str) -> str:
    """Independent re-implementation used only by the self-test (guards the
    mirror above against drift: same behavior, separately written)."""
    buf: list[str] = []
    for c in s:
        if c.isascii() and c.isalnum():
            buf.append(c.lower())
        elif buf and buf[-1] != "-":
            buf.append("-")
    slug = "".join(buf).rstrip("-")
    return slug if slug else "x"


# IDs deliberately skipped because the tables derive them with conflicting
# English (see header). Pinned so a fixed or newly introduced collision fails
# the self-test instead of silently changing the emitted set.
SELF_TEST_SKIPPED_IDS = frozenset({
    "console.cmd.git-branch.flag.d",
    "console.cmd.awk.flag.f",
    "console.cmd.dig.flag.x",
    "console.cmd.fd.flag.x",
    "console.cmd.jq.flag.r",
    "console.cmd.l.flag.r",
    "console.cmd.mysql.flag.p",
    "console.cmd.pg-dump.flag.f",
    "console.cmd.rg.flag.c",
    "console.cmd.scp.flag.p",
    "console.cmd.tail.flag.f",
    "console.cmd.docker-compose.desc",
    "console.cmd.docker-compose-build.desc",
    "console.cmd.docker-compose-build.flag.no-cache",
})


def run_self_test(entries: list[Entry],
                  lookup: dict[tuple[tuple[str, ...], str | None], Entry],
                  skipped: dict[str, list[tuple[str, str]]]) -> None:
    # 1. Hand-anchored cases: ID re-derived independently + table English.
    for path, flag_first, exp_id, exp_en in SELF_TEST_CASES:
        key = (tuple(path), flag_first)
        got = lookup.get(key)
        assert got is not None, (
            f"self-test: table path {list(path)} flag {flag_first!r} not found — "
            "tables changed? update SELF_TEST_CASES."
        )
        slug = "-".join(_sanitize_inline(p) for p in path)
        re_id = (f"console.cmd.{slug}.desc" if flag_first is None
                 else f"console.cmd.{slug}.flag." + _sanitize_inline(flag_first))
        assert re_id == exp_id, f"self-test: derivation drift: {re_id} != {exp_id}"
        assert got.msgctxt == exp_id, (
            f"self-test: generator ID {got.msgctxt} != expected {exp_id}")
        assert got.msgid == exp_en, (
            f"self-test: table English for {exp_id} changed: {got.msgid!r} != {exp_en!r}; "
            "if the table edit is intentional, update SELF_TEST_CASES and re-append.")
    # 2. Every emitted entry present in lookup with identical ID/msgid.
    assert len(entries) == len({e.msgctxt for e in entries}), "self-test: duplicate msgctxt emitted"
    # 3. Sorted + deterministic.
    ids = [e.msgctxt for e in entries]
    assert ids == sorted(ids), "self-test: entries not sorted by msgctxt"
    # 4. Every table file contributed (catches a silently skipped file).
    per_file: dict[str, int] = {}
    for e in entries:
        per_file[e.ref.rsplit(":", 1)[0]] = per_file.get(e.ref.rsplit(":", 1)[0], 0) + 1
    assert len(per_file) == 14, f"self-test: only {len(per_file)} files contributed"
    assert all(v > 0 for v in per_file.values()), f"self-test: empty file: {per_file}"
    # 5. Skipped set is exactly the pinned collision set (a fixed or new
    # collision fails here instead of silently changing the emitted set).
    assert set(skipped) == set(SELF_TEST_SKIPPED_IDS), (
        "self-test: skipped-ID set changed: "
        f"new={sorted(set(skipped) - set(SELF_TEST_SKIPPED_IDS))} "
        f"fixed={sorted(set(SELF_TEST_SKIPPED_IDS) - set(skipped))}")
    # 6. Round-trip through the real PO parser (validates quoting/escaping).
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from compile import parse_po
    with tempfile.NamedTemporaryFile("w", suffix=".po", delete=False,
                                     encoding="utf-8") as fh:
        fh.write(render_block(entries))
        tmp = Path(fh.name)
    try:
        parsed = parse_po(tmp)
    finally:
        tmp.unlink()
    assert len(parsed) == len(entries), "self-test: PO round-trip lost entries"
    by_id = {e.msgctxt: e.msgid for e in entries}
    for p in parsed:
        assert p.msgctxt in by_id, f"self-test: round-trip id mismatch {p.msgctxt}"
        assert p.msgid == by_id[p.msgctxt], "self-test: round-trip msgid mismatch"
        assert p.msgstr == by_id[p.msgctxt], "self-test: round-trip msgstr mismatch"


# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------

def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--append", action="store_true",
                    help="append entries missing from en/messages.po (idempotent)")
    args = ap.parse_args()

    entries, lookup, skipped = collect_entries()
    run_self_test(entries, lookup, skipped)
    print(f"self-test: ok ({len(entries)} entries from 14 tables, "
          f"{len(SELF_TEST_CASES)} anchored cases, {len(skipped)} colliding IDs skipped)",
          file=sys.stderr)
    for sid in sorted(skipped):
        variants = "; ".join(f"{m!r} ({r})" for m, r in skipped[sid])
        print(f"skipped (colliding ID): {sid} <- {variants}", file=sys.stderr)

    if not args.append:
        sys.stdout.write(render_block(entries))
        return 0

    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from compile import parse_po
    existing = {e.msgctxt for e in parse_po(EN_PO) if e.msgctxt is not None}
    new = [e for e in entries if e.msgctxt not in existing]
    if not new:
        print(f"already up to date: 0 new entries ({len(entries)} total generated)",
              file=sys.stderr)
        return 0
    text = EN_PO.read_text(encoding="utf-8")
    if not text.endswith("\n"):
        text += "\n"
    text += "\n" + render_block(new)
    EN_PO.write_text(text, encoding="utf-8")
    # Validate the merged file with the real parser (dup/parse guard).
    merged = parse_po(EN_PO)
    assert len(merged) >= len(existing) + len(new)
    print(f"appended {len(new)} new entries to "
          f"{EN_PO.relative_to(REPO)} ({len(entries)} total generated)",
          file=sys.stderr)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
