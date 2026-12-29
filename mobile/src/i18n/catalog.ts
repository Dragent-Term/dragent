/**
 * Mobile catalog loaders (t3). `en` is bundled synchronously (the fallback
 * must render before any fetch resolves); every other locale loads on demand
 * via a static dynamic-import table so Metro can code-split one chunk per
 * locale. Never collapse this into a variable import path (contract §5).
 *
 * Catalogs are sparse by design: missing entries fall back to current
 * English (contract §4). The en.json here is the bundled source for the t3
 * sample migration; `lingui extract` will promote these IDs into the
 * canonical PO (packages/i18n/locales/en/messages.po) in a follow-up —
 * until then this file documents the pending-PO set.
 */
import type { SupportedLocale } from "./locales";
import enMessages from "./locales/en.json";

export type Catalog = Record<string, string>;

export const enCatalog: Catalog = enMessages as Catalog;

export const CATALOG_LOADERS: Record<
  SupportedLocale,
  () => Promise<{ default: Catalog }>
> = {
  en: () => import("./locales/en.json"),
  es: () => import("./locales/es.json"),
  fr: () => import("./locales/fr.json"),
  de: () => import("./locales/de.json"),
  "pt-BR": () => import("./locales/pt-BR.json"),
  ja: () => import("./locales/ja.json"),
  ko: () => import("./locales/ko.json"),
  "zh-CN": () => import("./locales/zh-CN.json"),
  "zh-TW": () => import("./locales/zh-TW.json"),
  ru: () => import("./locales/ru.json"),
  tr: () => import("./locales/tr.json"),
};

export async function loadCatalog(locale: SupportedLocale): Promise<Catalog> {
  const mod = await CATALOG_LOADERS[locale]();
  return (mod.default ?? {}) as Catalog;
}
