/**
 * Mobile locale contract — mirrors packages/i18n/locales.ts (t2 canonical).
 *
 * Single source of truth for JS is packages/i18n/locales.ts; this file
 * duplicates the values so mobile/ stays self-contained for Metro bundling
 * (no cross-package imports) and keeps the t3 diff scoped to mobile/.
 * Any change here must update packages/i18n/locales.ts + scripts/i18n/check.py
 * (the gate enforces parity) — see docs/design/i18n/contract.md §§2–3,6.
 */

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

/**
 * Own-language labels for the LanguageSwitcher. Never translated — a reader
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
 * catalog loaders never use these. `zh-Hant` never falls through `zh`.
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

/** Persisted explicit choice (AsyncStorage). Same BCP-47 domain as the cookie. */
export const LOCALE_STORAGE_KEY = "dragent.locale.v1";

export function isSupportedLocale(tag: string): tag is SupportedLocale {
  return (SUPPORTED_LOCALES as readonly string[]).includes(tag);
}

/** Normalize one tag (`_`→`-`, case-insensitive) to a canonical locale. */
export function normalizeLocale(tag: string): SupportedLocale | null {
  const cleaned = tag.trim().replace(/_/g, "-");
  if (cleaned === "") return null;
  if (isSupportedLocale(cleaned)) return cleaned;
  const lower = cleaned.toLowerCase();
  const aliased = LOCALE_ALIASES[lower];
  if (aliased !== undefined) return aliased;
  // Real expo-localization tags carry script+region (`zh-Hant-TW`,
  // `zh-Hans-CN`): map by explicit script subtag — never by bare `zh`
  // prefix (`zh-Hant` ≠ `zh`, contract §6). Proposed upstream to t2
  // (packages/i18n/locales.ts handles `zh-Hant`/`zh-HK` but not the
  // combined script+region form iOS reports).
  if (lower.startsWith("zh-hant")) return "zh-TW";
  if (lower.startsWith("zh-hans")) return "zh-CN";
  const base = lower.split("-")[0];
  if (base === undefined) return null;
  for (const locale of SUPPORTED_LOCALES) {
    if (locale.toLowerCase() === base && !locale.includes("-")) return locale;
  }
  return null;
}

/**
 * Resolve an ordered preference list (explicit choice first, device hints
 * after) to one canonical locale. Unknown → en.
 */
export function resolveLocale(preferred: readonly string[]): SupportedLocale {
  for (const raw of preferred) {
    if (typeof raw !== "string") continue;
    const tag = raw.trim();
    if (tag === "") continue;
    const match = normalizeLocale(tag);
    if (match !== null) return match;
  }
  return DEFAULT_LOCALE;
}
