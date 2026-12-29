"use client";

/**
 * LanguageSwitcher (t4, contract §8):
 *
 * - Native `<select>` (free screen-reader + keyboard support, no custom
 *   menu a11y to maintain).
 * - Options in their own language (`LOCALE_LABELS`, never translated — a
 *   lost reader must recognize theirs), each with `lang`.
 * - No flags (flags name countries, not languages).
 * - The trigger shows the effective language (`value={current}`), never
 *   "Auto".
 * - Default behavior: persist the choice in the `dragent_locale` cookie +
 *   full reload so the server resolves it on the next request.
 */

import { LOCALE_COOKIE, LOCALE_LABELS, SUPPORTED_LOCALES } from "./locales";
import type { SupportedLocale } from "./locales";
import { useI18n } from "./client";

export function LanguageSwitcher({
  current,
  className = "",
}: {
  /** Effective locale the UI is actually in (from the server or provider). */
  current: SupportedLocale | string;
  className?: string;
}) {
  const { t } = useI18n();
  const label = t("language-switcher.label", "Language");

  function onChange(next: string) {
    const value = encodeURIComponent(next);
    // One year, Lax, whole site. The server reads it in
    // `resolveRequestLocaleFromHeaders` on the next request.
    document.cookie = `${LOCALE_COOKIE}=${value}; path=/; max-age=31536000; SameSite=Lax`;
    window.location.reload();
  }

  return (
    <label className={`inline-flex items-center gap-2 ${className}`}>
      <span className="sr-only">{label}</span>
      <select
        aria-label={label}
        value={SUPPORTED_LOCALES.includes(current as SupportedLocale) ? current : "en"}
        onChange={(event) => onChange(event.target.value)}
        className="cursor-pointer bg-transparent py-1 text-xs text-inherit outline-none"
      >
        {SUPPORTED_LOCALES.map((locale) => (
          <option key={locale} value={locale} lang={locale}>
            {LOCALE_LABELS[locale]}
          </option>
        ))}
      </select>
    </label>
  );
}
