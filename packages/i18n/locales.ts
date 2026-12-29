/**
 * Shared locale contract — single source of truth for JS surfaces.
 * Mirrored (by hand, checked by scripts/i18n/check.py) in:
 * - dragent/app/src/i18n.rs (desktop Rust)
 * - server/internal/i18n/i18n.go (server Go)
 *
 * Full spec: docs/design/i18n/contract.md §§2–6.
 */

/** Canonical BCP-47 keys. Storage, cookie, and catalog dirs use these. */
export const SUPPORTED_LOCALES = [
  "en",
  "es",
  "fr",
  "de",
  "pt-BR",
  "ja",
  "ko",
  "zh-CN",
  "zh-TW",
  "ru",
  "tr",
] as const;

export type SupportedLocale = (typeof SUPPORTED_LOCALES)[number];

export const DEFAULT_LOCALE: SupportedLocale = "en";

/** Cookie (web) carrying the explicit user choice. Native uses the app setting. */
export const LOCALE_COOKIE = "dragent_locale";

/**
 * Own-language labels for the LanguageSwitcher. Never translated: a reader
 * who lost their language must still recognize theirs. No flags.
 */
export const LOCALE_LABELS: Record<SupportedLocale, string> = {
  en: "English",
  es: "Español",
  fr: "Français",
  de: "Deutsch",
  "pt-BR": "Português (Brasil)",
  ja: "日本語",
  ko: "한국어",
  "zh-CN": "中文（简体）",
  "zh-TW": "繁體中文（台灣）",
  ru: "Русский",
  tr: "Türkçe",
};

/**
 * Non-canonical tags that resolve to a canonical key. Stored values and
 * catalog dirs never use these. `zh-Hant` never falls through `zh`: the
 * script-subtag mapping is explicit.
 */
export const LOCALE_ALIASES: Record<string, SupportedLocale> = {
  pt: "pt-BR",
  zh: "zh-CN",
  "zh-hans": "zh-CN",
  "zh-sg": "zh-CN",
  "zh-hant": "zh-TW",
  "zh-hk": "zh-TW",
  "zh-mo": "zh-TW",
};

/** QA-only runtime transforms, not shipped locales (contract §9). */
export const PSEUDO_LOCALES = ["en-XA", "en-XB"] as const;
export type PseudoLocale = (typeof PSEUDO_LOCALES)[number];

export function isPseudoLocale(tag: string): tag is PseudoLocale {
  return (PSEUDO_LOCALES as readonly string[]).includes(tag);
}

export function isSupportedLocale(tag: string): tag is SupportedLocale {
  return (SUPPORTED_LOCALES as readonly string[]).includes(tag);
}

/** Normalize one tag (`_`→`-`, case-insensitive) to a canonical locale. */
export function normalizeLocale(tag: string): SupportedLocale | null {
  const cleaned = tag.trim().replace(/_/g, "-");
  if (cleaned === "") return null;
  if (isSupportedLocale(cleaned)) return cleaned;
  const lower = cleaned.toLowerCase();
  // Direct alias hit (covers pt, zh, zh-Hant, … as full tags).
  const aliased = LOCALE_ALIASES[lower];
  if (aliased !== undefined) return aliased;
  // Region-only fallback for canonically regioned locales: es-MX → es.
  // Script subtags never prefix-match (zh-Hant ≠ zh): only exact-region
  // stripping, and only onto base locales that have no region.
  const base = lower.split("-")[0];
  if (base === undefined) return null;
  for (const locale of SUPPORTED_LOCALES) {
    if (locale.toLowerCase() === base && !locale.includes("-")) return locale;
  }
  return null;
}

/**
 * Resolve an ordered preference list (explicit choice first, device hints
 * after) to one canonical locale. Unknown → en. Pseudo-locales pass through
 * only when explicitly requested (first position); hints never select them.
 */
export function resolveLocale(preferred: readonly string[]): SupportedLocale {
  for (let i = 0; i < preferred.length; i++) {
    const raw = preferred[i];
    if (raw === undefined) continue;
    const tag = raw.trim();
    if (tag === "") continue;
    if (isPseudoLocale(tag)) continue;
    const match = normalizeLocale(tag);
    if (match !== null) return match;
  }
  return DEFAULT_LOCALE;
}

/**
 * Resolve with pseudo-locale support: returns "en-XA"/"en-XB" only when the
 * explicit choice (first preference) is one; every other path yields a
 * shippable locale. Use this at provider boundaries; use resolveLocale where
 * pseudo must be impossible (persistence, negotiation).
 */
export function resolveLocaleWithPseudo(
  preferred: readonly string[],
): SupportedLocale | PseudoLocale {
  const first = (preferred[0] ?? "").trim();
  if (isPseudoLocale(first)) return first;
  return resolveLocale(preferred);
}

/** Parse an Accept-Language header into tags ordered by q-value (stable). */
export function parseAcceptLanguage(header: string): string[] {
  const ranked: { tag: string; q: number; index: number }[] = [];
  const parts = header.split(",");
  for (let index = 0; index < parts.length; index++) {
    const part = parts[index];
    if (part === undefined) continue;
    const [range, ...params] = part.split(";").map((s) => s.trim());
    if (range === undefined || range === "" || range === "*") continue;
    let q = 1;
    for (const param of params) {
      const m = /^q=([0-9.]+)$/.exec(param);
      if (m?.[1] !== undefined) {
        const parsed = Number.parseFloat(m[1]);
        if (Number.isFinite(parsed)) q = Math.min(1, Math.max(0, parsed));
      }
    }
    if (q > 0) ranked.push({ tag: range, q, index });
  }
  ranked.sort((a, b) => b.q - a.q || a.index - b.index);
  return ranked.map((r) => r.tag);
}

export type LocaleSource = "choice" | "cookie" | "client" | "header" | "fallback";

/**
 * Server/RSC resolution: explicit choice → cookie → Accept-Language → en.
 * Never resolves one visitor from another's cookie (marketing rule).
 */
export function resolveRequestLocale(
  choice: string | null | undefined,
  cookie: string | null | undefined,
  acceptLanguage: string | null | undefined,
): { locale: SupportedLocale; source: LocaleSource } {
  if (choice !== null && choice !== undefined && choice.trim() !== "") {
    return { locale: resolveLocale([choice]), source: "choice" };
  }
  if (cookie !== null && cookie !== undefined && cookie.trim() !== "") {
    const match = normalizeLocale(cookie);
    if (match !== null) return { locale: match, source: "cookie" };
  }
  if (acceptLanguage !== null && acceptLanguage !== undefined && acceptLanguage !== "") {
    return { locale: resolveLocale(parseAcceptLanguage(acceptLanguage)), source: "header" };
  }
  return { locale: DEFAULT_LOCALE, source: "fallback" };
}
