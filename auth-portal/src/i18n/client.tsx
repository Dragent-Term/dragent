"use client";

/**
 * Auth-portal client i18n provider (t4). Follows the `react.tsx`
 * pattern (contract §7b):
 *
 * - Module scope activates DEFAULT (English) deliberately: inferring the
 *   locale pre-mount without server catalogs caused a hydration mismatch
 *   (server HTML in one language, first client render in another) on every
 *   translated node.
 * - When the server supplies locale + catalog (`initialMessages`), the
 *   initial state renders from it, so hydration matches exactly.
 * - Otherwise the switch happens post-mount (cookie → navigator.languages
 *   → en), generation-guarded so a slow earlier load never overwrites a
 *   newer one.
 * - `<html lang>` is synced on every change.
 *
 * React Compiler note (contract §12 hazard): the React Compiler hazard comes from
 * Lingui macros — the compiler can hoist JSX out of `<Trans>` or rename
 * shadowed placeholders, so extraction and the compiled build disagree and
 * pages render raw IDs. This proof uses plain `t(id, message, vars)` calls
 * and a macro-free `Trans` (plain string props, no extraction step), so
 * there is nothing for the compiler to move or rename: the module is safe
 * under both the default build and a React-Compiler build. When Lingui
 * macros land, add the compiled-IDs gate before shipping.
 */

import {
  createContext,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import {
  CATALOG_LOADERS,
  createI18nInstance,
  type Catalog,
  type I18n,
  type MessageVars,
} from "../../../packages/i18n/runtime";
import {
  DEFAULT_LOCALE,
  LOCALE_COOKIE,
  resolveLocale,
  type SupportedLocale,
} from "./locales";
import enMessages from "../../../packages/i18n/locales/en/messages.json";

const englishCatalog = enMessages as Catalog;

/** Module-scope DEFAULT activation. Never infer pre-mount (see above). */
const defaultI18n: I18n = createI18nInstance(
  DEFAULT_LOCALE,
  englishCatalog,
  englishCatalog,
);

export interface InitialMessages {
  locale: SupportedLocale;
  catalog: Catalog;
}

const I18nContext = createContext<I18n>(defaultI18n);

function fromServerProps(
  locale: SupportedLocale | undefined,
  initialMessages: InitialMessages | undefined,
): I18n | null {
  if (
    locale !== undefined &&
    initialMessages !== undefined &&
    initialMessages.locale === locale
  ) {
    return createI18nInstance(locale, initialMessages.catalog, englishCatalog);
  }
  return null;
}

function readLocaleCookie(): string {
  if (typeof document === "undefined") return "";
  const found = document.cookie
    .split(";")
    .map((c) => c.trim())
    .find((c) => c.startsWith(`${LOCALE_COOKIE}=`));
  return found === undefined
    ? ""
    : decodeURIComponent(found.slice(LOCALE_COOKIE.length + 1));
}

function navigatorLanguages(): string[] {
  if (typeof navigator === "undefined") return [];
  const langs = navigator.languages;
  if (!Array.isArray(langs)) return [];
  return langs.filter((l): l is string => typeof l === "string");
}

export function I18nProvider({
  locale: serverLocale,
  initialMessages,
  children,
}: {
  locale?: SupportedLocale;
  initialMessages?: InitialMessages;
  children: ReactNode;
}) {
  // The server catalog (when supplied) is derived during render so the
  // first client render matches the SSR HTML exactly — no post-mount
  // setState needed, no hydration mismatch. Only the client-inferred
  // locale (no server catalog) lives in state, and it is set from the
  // async load callback below, never synchronously in the effect.
  const serverI18n = useMemo(
    () => fromServerProps(serverLocale, initialMessages),
    [serverLocale, initialMessages],
  );
  const [override, setOverride] = useState<I18n | null>(null);
  const [prevServer, setPrevServer] = useState<I18n | null>(serverI18n);
  if (serverI18n !== prevServer) {
    setPrevServer(serverI18n);
    setOverride(null);
  }
  const i18n = override ?? serverI18n ?? defaultI18n;
  const generation = useRef(0);

  useEffect(() => {
    // Server supplied locale+catalog: hydration already matches.
    if (serverI18n !== null) return;
    // No server catalog: infer post-mount (cookie → navigator.languages
    // → en), generation-guarded so a slow load never overwrites a newer one.
    const my = ++generation.current;
    const cookie = readLocaleCookie();
    const wanted = resolveLocale(
      cookie !== "" ? [cookie, ...navigatorLanguages()] : navigatorLanguages(),
    );
    if (wanted === defaultI18n.locale) return;
    let cancelled = false;
    CATALOG_LOADERS[wanted]()
      .then((mod) => {
        if (!cancelled && my === generation.current) {
          setOverride(createI18nInstance(wanted, mod.default, englishCatalog));
        }
      })
      .catch(() => {
        // Catalog load failure: stay on English, keep the app interactive
        // (contract §4.4 — retry is explicit via the LanguageSwitcher).
      });
    return () => {
      cancelled = true;
    };
  }, [serverI18n]);

  // Keep <html lang> in sync (contract §7b).
  useEffect(() => {
    document.documentElement.lang = i18n.locale;
  }, [i18n.locale]);

  return <I18nContext.Provider value={i18n}>{children}</I18nContext.Provider>;
}

export interface TFunction {
  (id: string, message: string, vars?: MessageVars): string;
  readonly locale: SupportedLocale | string;
}

/** Client translation hook. Formatters take `locale` explicitly. */
export function useI18n(): { t: TFunction; locale: string } {
  const i18n = useContext(I18nContext);
  return useMemo(() => {
    const t = ((id: string, message: string, vars?: MessageVars) =>
      i18n.t(id, message, vars)) as TFunction;
    return { t, locale: i18n.locale };
  }, [i18n]);
}

/**
 * Macro-free translation component. Plain string props (no JSX hoisting
 * surface for React Compiler), re-renders with its message on locale change.
 */
export function Trans({
  id,
  message,
  values,
}: {
  id: string;
  message: string;
  values?: MessageVars;
}) {
  const { t } = useI18n();
  return <>{t(id, message, values)}</>;
}
