/**
 * Auth-portal server i18n (t4). Follows the `server.ts` pattern
 * (contract §7b):
 *
 * - One instance per locale, cached in a module Map. The global singleton is
 *   never `activate()`d during SSR — RSC rendering must not leak one
 *   visitor's locale into another's (contract §6).
 * - RSC layouts AND pages call `preloadServerLocale(locale)` then
 *   `initServerI18n(locale)` (layouts don't re-run on client navigation, so
 *   calling only in pages drops translations after navigation).
 * - Route handlers take the instance explicitly; formatters get
 *   `i18n.locale` explicitly.
 * - Pass **locale + catalog** to the client provider, never the instance.
 *
 * SERVER-ONLY: import from RSC layouts/pages/route handlers. Never import
 * this module from a `"use client"` component (it reads `next/headers`).
 */

import { cookies, headers } from "next/headers";
import {
  CATALOG_LOADERS,
  createI18nInstance,
  type Catalog,
  type I18n,
} from "../../../packages/i18n/runtime";
import {
  DEFAULT_LOCALE,
  resolveRequestLocale,
  type SupportedLocale,
} from "./locales";

/** One instance per locale. Never a global activated singleton. */
const instances = new Map<SupportedLocale, I18n>();

async function loadCatalog(locale: SupportedLocale): Promise<Catalog> {
  const mod = await CATALOG_LOADERS[locale]();
  return mod.default;
}

/**
 * Preload a locale's catalog into the per-locale cache. Idempotent —
 * concurrent RSC renders for the same locale share one load.
 */
export async function preloadServerLocale(
  locale: SupportedLocale,
): Promise<void> {
  if (instances.has(locale)) return;
  const [catalog, english] = await Promise.all([
    loadCatalog(locale),
    locale === DEFAULT_LOCALE
      ? loadCatalog(DEFAULT_LOCALE)
      : loadCatalog(DEFAULT_LOCALE),
  ]);
  instances.set(locale, createI18nInstance(locale, catalog, english));
}

/**
 * Bind the already-preloaded instance for this render. Throws unless
 * `preloadServerLocale(locale)` completed first — a missing preload is a
 * bug, not a fallback (mirrors `getI18nInstance`).
 */
export async function initServerI18n(locale: SupportedLocale): Promise<I18n> {
  const instance = instances.get(locale);
  if (instance === undefined) {
    throw new Error(
      `initServerI18n(${locale}) called before preloadServerLocale(${locale})`,
    );
  }
  return instance;
}

/**
 * Resolve the request locale: explicit choice → `dragent_locale` cookie →
 * weighted Accept-Language → en (contract §6).
 */
export async function resolveRequestLocaleFromHeaders(
  choice: string | null = null,
): Promise<{ locale: SupportedLocale; source: string }> {
  const cookieStore = await cookies();
  const cookie = cookieStore.get("dragent_locale")?.value ?? null;
  const headerList = await headers();
  const acceptLanguage = headerList.get("accept-language");
  return resolveRequestLocale(choice, cookie, acceptLanguage);
}

/**
 * Convenience for RSC layouts/pages: resolve → preload → return the
 * locale + catalog pair the client provider needs. The cached per-locale
 * instance makes repeat calls within a render cheap.
 */
export async function getLocaleAndCatalog(): Promise<{
  locale: SupportedLocale;
  catalog: Catalog;
}> {
  const { locale } = await resolveRequestLocaleFromHeaders();
  await preloadServerLocale(locale);
  const i18n = await initServerI18n(locale);
  return { locale, catalog: i18n.catalog };
}
