/**
 * Mobile I18nProvider (Expo RN, contract §7a).
 *
 * Lingui-based (t2 decision — no second system):
 *   @lingui/core for the instance + catalogs, @lingui/react for
 *   <Trans>/<I18nProvider>/useLingui. No macros in t3 (avoids the
 *   babel/SWC + React-Compiler compiled-IDs hazard, contract §12);
 *   `<Trans id="…" message="…" />` and `i18n._({ id, message, values })`
 *   carry stable IDs + English defaults explicitly.
 *
 * Props mirror the shared React provider pattern
 (contract §7a):
 * - `locale?`: explicit choice (picker/device setting). Omitted → infer
 *   after mount (persisted > device > en) so first paint never blocks on
 *   storage when the caller already knows the locale.
 * - `initialMessages?`: preloaded `{ locale, catalog }` (tests / future SSR
 *   hydration). Skips the fetch for that locale.
 * - `deferUntilReady` default **true** on native — hold first paint until
 *   the catalog resolves, avoiding an English flash. Passing `false`
 *   reproduces the English-flash bug (deliberate opt-out for tests).
 *
 * `en` is bundled synchronously; other supported set locales lazy-load via the
 * static CATALOG_LOADERS table (one chunk each, never a variable path).
 * Concurrent activations are generation-guarded: a slow earlier request
 * never overwrites a newer one. Missing entries fall back to English.
 */
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import type { ReactNode } from "react";
import { setupI18n } from "@lingui/core";
import type { I18n } from "@lingui/core";
import { I18nProvider as LinguiProvider } from "@lingui/react";
import { DEFAULT_LOCALE, isSupportedLocale, type SupportedLocale } from "./locales";
import { enCatalog, loadCatalog, type Catalog } from "./catalog";
import {
  inferLocale,
  loadPersistedLocale,
  persistLocale,
  type LocaleStore,
} from "./localeStorage";

export interface InitialMessages {
  locale: SupportedLocale;
  messages: Catalog;
}

export interface MobileI18nProviderProps {
  children: ReactNode;
  /** Explicit choice; when omitted the provider infers (persisted > device > en). */
  locale?: SupportedLocale | undefined;
  /** Preloaded catalog; skips the async load for that locale. */
  initialMessages?: InitialMessages | undefined;
  /** Hold first paint until the catalog resolves. Default true (native). */
  deferUntilReady?: boolean | undefined;
  /** Injectable storage for tests; defaults to AsyncStorage. */
  storage?: LocaleStore | undefined;
  /** Injectable device locales for tests; defaults to expo-localization/Intl. */
  deviceLocales?: readonly string[] | undefined;
}

interface LocaleContextValue {
  locale: SupportedLocale;
  ready: boolean;
  setLocale: (next: SupportedLocale) => Promise<void>;
  i18n: I18n;
}

const LocaleContext = createContext<LocaleContextValue | null>(null);

function syncDocumentLang(locale: SupportedLocale): void {
  // Web (expo-web) equivalent of <html lang>: keep it in sync so
  // screen readers + spellcheck follow the in-app choice. No-op on native.
  try {
    if (typeof document !== "undefined" && document.documentElement) {
      document.documentElement.setAttribute("lang", locale);
    }
  } catch {
    // Ignore — native has no document.
  }
}

export function MobileI18nProvider({
  children,
  locale: explicitLocale,
  initialMessages,
  deferUntilReady = true,
  storage,
  deviceLocales,
}: MobileI18nProviderProps): React.JSX.Element | null {
  const [lingui] = useState<I18n>(() => {
    const instance = setupI18n({
      locale: DEFAULT_LOCALE,
      messages: { en: enCatalog },
    });
    // Ensure English is usable synchronously before any async load.
    try {
      instance.loadAndActivate({ locale: DEFAULT_LOCALE, messages: enCatalog });
    } catch {
      // setupI18n already seeded; activation is best-effort here.
    }
    if (initialMessages && isSupportedLocale(initialMessages.locale)) {
      try {
        instance.loadAndActivate({
          locale: initialMessages.locale,
          messages: initialMessages.messages,
        });
      } catch {
        // Fall through — async path below will retry.
      }
    }
    return instance;
  });

  const [activeLocale, setActiveLocale] = useState<SupportedLocale>(
    () =>
      explicitLocale ??
      (initialMessages && isSupportedLocale(initialMessages.locale)
        ? initialMessages.locale
        : DEFAULT_LOCALE),
  );
  const [ready, setReady] = useState<boolean>(
    () =>
      explicitLocale === DEFAULT_LOCALE ||
      (initialMessages !== undefined && initialMessages.locale === DEFAULT_LOCALE) ||
      (explicitLocale !== undefined && initialMessages !== undefined && explicitLocale === initialMessages.locale),
  );
  const generation = useRef(0);

  const activate = useCallback(
    async (target: SupportedLocale): Promise<void> => {
      const my = ++generation.current;
      try {
        const catalog =
          target === DEFAULT_LOCALE
            ? enCatalog
            : initialMessages && initialMessages.locale === target
              ? initialMessages.messages
              : await loadCatalog(target);
        if (my !== generation.current) return; // stale request loses
        lingui.loadAndActivate({ locale: target, messages: catalog });
        if (my !== generation.current) return;
        setActiveLocale(target);
        syncDocumentLang(target);
      } catch {
        // Catalog load failure (contract §4.4): stay on English, keep the
        // app interactive. Retry is explicit via setLocale.
        if (my !== generation.current) return;
        try {
          lingui.loadAndActivate({ locale: DEFAULT_LOCALE, messages: enCatalog });
        } catch {
          // Ignore — English was seeded at construction.
        }
        setActiveLocale(DEFAULT_LOCALE);
      } finally {
        if (my === generation.current) setReady(true);
      }
    },
    [lingui, initialMessages],
  );

  const setLocale = useCallback(
    async (next: SupportedLocale): Promise<void> => {
      if (!isSupportedLocale(next)) next = DEFAULT_LOCALE;
      await persistLocale(next, storage);
      await activate(next);
    },
    [activate, storage],
  );

  // Initial resolution: explicit prop > initialMessages > persisted > device > en.
  useEffect(() => {
    let cancelled = false;
    (async () => {
      if (explicitLocale) {
        if (!cancelled) await activate(explicitLocale);
        return;
      }
      if (initialMessages) {
        if (!cancelled) await activate(initialMessages.locale);
        // If the device/persisted choice differs from the preloaded one,
        // adopt it post-mount (avoids hydration-style mismatch on web).
        const persisted = await loadPersistedLocale(storage);
        if (cancelled) return;
        const resolved = inferLocale(persisted ?? null, deviceLocales);
        if (resolved !== initialMessages.locale) await activate(resolved);
        return;
      }
      const persisted = await loadPersistedLocale(storage);
      if (cancelled) return;
      await activate(inferLocale(persisted, deviceLocales));
    })().catch(() => {
      if (!cancelled) setReady(true);
    });
    return () => {
      cancelled = true;
    };
  }, [explicitLocale, initialMessages, activate, storage, deviceLocales]);

  // Keep <html lang> in sync on web when the locale prop changes.
  useEffect(() => {
    syncDocumentLang(activeLocale);
  }, [activeLocale]);

  const value = useMemo<LocaleContextValue>(
    () => ({ locale: activeLocale, ready, setLocale, i18n: lingui }),
    [activeLocale, ready, setLocale, lingui],
  );

  if (deferUntilReady && !ready) return null;

  return (
    <LocaleContext.Provider value={value}>
      <LinguiProvider i18n={lingui}>{children}</LinguiProvider>
    </LocaleContext.Provider>
  );
}

/** Alias matching the task/contract name (`I18nProvider`). */
export const I18nProvider = MobileI18nProvider;

/** Current canonical locale; 'en' outside a provider (tests). */
export function useI18nLocale(): SupportedLocale {
  const ctx = useContext(LocaleContext);
  return ctx?.locale ?? DEFAULT_LOCALE;
}

/** Persist + activate a new locale; no-op outside a provider. */
export function useSetLocale(): (next: SupportedLocale) => Promise<void> {
  const ctx = useContext(LocaleContext);
  return ctx?.setLocale ?? (async () => {});
}

/** Whether the catalog for the active locale has resolved. */
export function useI18nReady(): boolean {
  const ctx = useContext(LocaleContext);
  return ctx?.ready ?? true;
}
