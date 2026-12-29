/**
 * Device locale hints for inferLocale (contract §6.3).
 *
 * Precedence inside this module: expo-localization `getLocales()` (ordered
 * user preference list) → `Intl.DateTimeFormat().resolvedOptions().locale`.
 * Returns BCP-47 tags (`en-US`, `pt-BR`, …); normalization to the canonical
 * supported set happens in `resolveLocale()` (locales.ts).
 *
 * Safe in Node/tests: missing native module falls back to Intl/[].
 */
export function getDeviceLocales(): string[] {
  try {
    // Require lazily so Node/tsx tests without native modules still run.
    // eslint-disable-next-line @typescript-eslint/no-require-imports
    const mod = require("expo-localization") as {
      getLocales?: () => Array<{ languageTag?: string; languageCode?: string | null }>;
    };
    const locales = mod.getLocales?.() ?? [];
    const tags: string[] = [];
    for (const entry of locales) {
      if (entry.languageTag) tags.push(entry.languageTag);
      else if (entry.languageCode) tags.push(entry.languageCode);
    }
    if (tags.length > 0) return tags;
  } catch {
    // Fall through to Intl below.
  }
  try {
    const tag = Intl.DateTimeFormat().resolvedOptions().locale;
    if (tag) return [tag];
  } catch {
    // Ignore — caller falls back to en.
  }
  return [];
}
