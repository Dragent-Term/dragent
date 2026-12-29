/**
 * useFormat: locale-aware dates/numbers fed by the active locale (contract §7a).
 *
 * Always passes an explicit locale to Intl — never relies on the ambient
 * default — so formatters follow the in-app choice, not the OS default.
 * Pure helpers take `locale` explicitly for non-JSX call sites
 * (usage/types.ts, tasks/types.ts).
 */
import { useMemo } from "react";
import { useLingui } from "@lingui/react";
import { DEFAULT_LOCALE } from "./locales";

export function formatDate(
  value: number | Date,
  locale: string,
  options?: Intl.DateTimeFormatOptions,
): string {
  try {
    return new Intl.DateTimeFormat(locale, options).format(value);
  } catch {
    return new Intl.DateTimeFormat(DEFAULT_LOCALE, options).format(value);
  }
}

export function formatNumber(
  value: number,
  locale: string,
  options?: Intl.NumberFormatOptions,
): string {
  try {
    return new Intl.NumberFormat(locale, options).format(value);
  } catch {
    return new Intl.NumberFormat(DEFAULT_LOCALE, options).format(value);
  }
}

/** "$0.42" / "$1,204" — locale-aware grouping, USD code preserved. */
export function formatCurrency(amount: number, locale: string): string {
  if (amount >= 1000) {
    return `$${formatNumber(Math.round(amount), locale)}`;
  }
  try {
    return new Intl.NumberFormat(locale, {
      style: "currency",
      currency: "USD",
      minimumFractionDigits: 2,
      maximumFractionDigits: 2,
    }).format(amount);
  } catch {
    return `$${amount.toFixed(2)}`;
  }
}

/** Short month/day for due dates ("Mar 4"), explicit locale. */
export function formatDueDate(dueAt: number, locale: string): string {
  return formatDate(dueAt, locale, { month: "short", day: "numeric" });
}

export interface FormatApi {
  readonly locale: string;
  readonly formatDate: (value: number | Date, options?: Intl.DateTimeFormatOptions) => string;
  readonly formatNumber: (value: number, options?: Intl.NumberFormatOptions) => string;
  readonly formatCurrency: (amount: number) => string;
  readonly formatDueDate: (dueAt: number) => string;
}

export function useFormat(): FormatApi {
  let locale: string = DEFAULT_LOCALE;
  try {
    const { i18n } = useLingui();
    if (typeof i18n.locale === "string" && i18n.locale.length > 0) locale = i18n.locale;
  } catch {
    // Outside a provider (tests): fall back to en.
  }
  return useMemo<FormatApi>(
    () => ({
      locale,
      formatDate: (value, options) => formatDate(value, locale, options),
      formatNumber: (value, options) => formatNumber(value, locale, options),
      formatCurrency: (amount) => formatCurrency(amount, locale),
      formatDueDate: (dueAt) => formatDueDate(dueAt, locale),
    }),
    [locale],
  );
}
