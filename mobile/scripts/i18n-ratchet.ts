/**
 * Shared collector for the i18n ratchet (test + allowlist generator).
 * See i18n-ratchet.test.ts for the gate semantics.
 */
import { readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";

export const MOBILE = resolve(__dirname, "..");
export const ALLOWLIST_PATH = join(__dirname, "i18n-ratchet.allowlist.json");

/** Enforced: t3-migrated high-traffic surfaces (ratchet lives here). */
export const ENFORCED_DIRS = [
  "app",
  "src/navigation",
  "src/features/home",
  "src/features/welcome",
  "src/features/settings",
  "src/notifications",
  "src/features/chat",
  "src/tasks",
  "src/usage",
  "src/components",
];

/** User-visible string props (Button label, a11y, placeholders, …). */
const STRING_PROP_RE =
  /\b(label|title|message|subtitle|placeholder|accessibilityLabel|accessibilityHint|hint|lead|text|detail|eyebrow)\s*=\s*"([^"]+)"|\blabel\s*=\s*\{?"([^"}`]+)"\}?/g;

/** JSX text nodes: `>Some copy<` (excludes expressions, tags, whitespace). */
const JSX_TEXT_RE = /(?<![=-])>([^<>{}]+)</g;

/** Technical literals that never translate (contract §2.8) — not failures. */
const TECHNICAL_RE =
  /^(Dragent|iOS|Android|TestFlight|E2EE|QR|URL|API|SDK|OS|[\d\s.,:;!?…\-–—()[\]/\\'"`+*=|&%$#@~^<>{}]+|…|\d+[smhd]|\d+:\d+)$/;

/**
 * Human-copy heuristic: JSX `>…<` also matches code fragments (`=>`,
 * `(); return (`, `params.deviceId`). Real copy is single-line, starts
 * with a letter/digit/quote/paren/ellipsis/CJK, has no code tokens, and
 * has no `word.word` property access. Keeps the ratchet focused on UI copy.
 */
const CODE_TOKEN_RE =
  /(=>|&&|\|\||\/\/|\/\*|\*\/|querySelector|\breturn\b|\bconst\b|\bfunction\b|\bimport\b|\brequire\b|\bvoid\b|\bnull\b|\bundefined\b|\btrue\b|\bfalse\b|\bnew\s|\btypeof\b|\buseState\b|\buseRef\b|\buseCallback\b|\buseEffect\b|\buseMemo\b)/;
const PROP_ACCESS_RE = /\w\.\w/;

function isHumanCopy(raw: string): boolean {
  if (raw.length < 2 || raw.length > 300) return false;
  if (raw.includes("\n") || raw.includes("\t")) return false;
  if (/[;()=[\]{}]/.test(raw)) return false;
  if (CODE_TOKEN_RE.test(raw)) return false;
  if (PROP_ACCESS_RE.test(raw)) return false;
  // TypeScript generics (`Props<T> extends Foo<T>`): never UI copy.
  if (/^(extends|import|export|from|interface|type)\b/.test(raw)) return false;
  if (!/^[A-Za-z0-9À-ÿ一-鿿가-힣"'“‘(…]/.test(raw)) return false;
  if (!/[A-Za-zÀ-ÿ一-鿿가-힣]/.test(raw)) return false;
  return true;
}

function walkSync(dir: string, out: string[] = []): string[] {
  let entries: string[] = [];
  try {
    entries = readdirSync(dir);
  } catch {
    return out;
  }
  for (const entry of entries) {
    const full = join(dir, entry);
    try {
      // eslint-disable-next-line @typescript-eslint/no-require-imports
      const { statSync } = require("node:fs") as typeof import("node:fs");
      const st = statSync(full);
      if (st.isDirectory()) walkSync(full, out);
      else if (full.endsWith(".tsx") && !full.endsWith(".test.tsx")) out.push(full);
    } catch {
      continue;
    }
  }
  return out;
}

export function collectRawStrings(): string[] {
  const found = new Set<string>();
  for (const dir of ENFORCED_DIRS) {
    for (const file of walkSync(join(MOBILE, dir))) {
      let src = "";
      try {
        src = readFileSync(file, "utf8");
      } catch {
        continue;
      }
      const withoutTransMessages = src.replace(/<Trans\b[^>]*\bmessage\s*=\s*"[^"]*"/g, (m) =>
        m.replace(/\bmessage\s*=\s*"[^"]*"/, 'message=""'),
      );
      for (const m of withoutTransMessages.matchAll(STRING_PROP_RE)) {
        const raw = (m[2] ?? m[3] ?? "").trim();
        if (raw.length < 2) continue;
        if (TECHNICAL_RE.test(raw)) continue;
        if (!isHumanCopy(raw)) continue;
        found.add(raw);
      }
      for (const m of withoutTransMessages.matchAll(JSX_TEXT_RE)) {
        const raw = (m[1] ?? "").trim();
        if (raw.length < 2) continue;
        if (raw.includes("i18n._") || raw.startsWith("{") || raw.startsWith("//")) continue;
        if (TECHNICAL_RE.test(raw)) continue;
        if (!isHumanCopy(raw)) continue;
        if (/^[A-Za-z_$][A-Za-z0-9_$]*(\.[A-Za-z_$][A-Za-z0-9_$]*)+$/.test(raw)) continue;
        found.add(raw);
      }
    }
  }
  return [...found].sort();
}

export function loadAllowlist(): string[] {
  try {
    const raw = readFileSync(ALLOWLIST_PATH, "utf8");
    const parsed: unknown = JSON.parse(raw);
    if (Array.isArray(parsed)) return parsed.filter((s): s is string => typeof s === "string").sort();
  } catch {
    // Missing allowlist = everything is new (fail loudly, don't silently pass).
  }
  return [];
}
