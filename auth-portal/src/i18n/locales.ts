/**
 * Auth-portal locale contract (t4). Thin surface wrapper over the shared
 * skeleton in `packages/i18n` (contract §§2–6): the canonical locale list,
 * own-language labels, aliases, and resolution live there and are
 * re-exported here so app code imports from `@/i18n/locales`.
 *
 * Resolution is cookie → Accept-Language → en (contract §6). Auth copy is
 * high-stakes (sign-in errors, billing gating), so every migrated string
 * keeps its English fallback; emails stay English (contract §11).
 */

export {
  DEFAULT_LOCALE,
  LOCALE_COOKIE,
  LOCALE_LABELS,
  SUPPORTED_LOCALES,
  isSupportedLocale,
  normalizeLocale,
  parseAcceptLanguage,
  resolveLocale,
  resolveRequestLocale,
} from "../../../packages/i18n/locales";
export type { SupportedLocale } from "../../../packages/i18n/locales";
