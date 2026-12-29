/**
 * Minimal message runtime for the i18n skeleton: lazy catalogs, English
 * fallback, pseudo-localization, and an ICU MessageFormat subset
 * ({var}, plural/select with `other`, `#` = formatted number).
 *
 * This is intentionally dependency-free so every surface can prove the
 * contract today. t3/t4 replace render paths with Lingui (@lingui/core +
 * @lingui/react), which supports the full syntax including <0>…</0>.
 * Catalog JSON is produced by scripts/i18n/compile.py — never hand-edit it.
 *
 * Full spec: docs/design/i18n/contract.md §§4–5, 9–10.
 */
import {
  DEFAULT_LOCALE,
  LOCALE_COOKIE,
  PSEUDO_LOCALES,
  isPseudoLocale,
  isSupportedLocale,
  resolveLocale,
  type PseudoLocale,
  type SupportedLocale,
} from "./locales";

export type Locale = SupportedLocale | PseudoLocale;

/** msgctxt → translated msgstr. Missing key = fall back to English. */
export type Catalog = Record<string, string>;

export type MessageVars = Record<string, string | number | boolean>;

export type CatalogLoader = (locale: SupportedLocale) => Promise<Catalog>;

/**
 * Lazy per-locale loaders. One static entry per locale so bundlers emit one
 * chunk each — never collapse this into a variable import path (contract §5).
 * `en` always loads first (the fallback must resolve before first render;
 * t3/t4 import it statically so it ships in the main bundle).
 */
export const CATALOG_LOADERS: Record<SupportedLocale, () => Promise<{ default: Catalog }>> = {
  en: () => import("./locales/en/messages.json"),
  es: () => import("./locales/es/messages.json"),
  fr: () => import("./locales/fr/messages.json"),
  de: () => import("./locales/de/messages.json"),
  "pt-BR": () => import("./locales/pt-BR/messages.json"),
  ja: () => import("./locales/ja/messages.json"),
  ko: () => import("./locales/ko/messages.json"),
  "zh-CN": () => import("./locales/zh-CN/messages.json"),
  "zh-TW": () => import("./locales/zh-TW/messages.json"),
  ru: () => import("./locales/ru/messages.json"),
  tr: () => import("./locales/tr/messages.json"),
};

function defaultLoadCatalog(locale: SupportedLocale): Promise<Catalog> {
  return CATALOG_LOADERS[locale]().then((mod) => mod.default);
}

export interface I18nOptions {
  loadCatalog?: CatalogLoader;
  /** Preloaded catalog (SSR `initialMessages`); skips the fetch. */
  initialMessages?: { locale: SupportedLocale; catalog: Catalog };
}

const ACCENTED: Record<string, string> = {
  a: "å", A: "Å", e: "ë", E: "Ë", i: "ï", I: "Ï", o: "ö", O: "Ö",
  u: "ü", U: "Ü", y: "ÿ", Y: "Ÿ", c: "ç", C: "Ç", n: "ñ", N: "Ñ",
  d: "ð", D: "Ð",
};

/**
 * QA-only pseudo-localization (contract §9). en-XA: accented + wrapped +
 * ~40% padding (catches truncation and bypassed strings). en-XB: reversed
 * (bidi layout QA). Never persisted, never negotiated.
 */
export function pseudoLocalize(text: string, which: PseudoLocale): string {
  if (which === "en-XB") return `⟦‮${[...text].reverse().join("")}‬⟧`;
  const accented = text.replace(/[a-zA-Z]/g, (ch) => ACCENTED[ch] ?? ch);
  const padLen = Math.ceil(text.length * 0.4);
  return `⟦${accented}${"~".repeat(padLen)}⟧`;
}

function formatNumber(value: number, locale: string): string {
  try {
    return new Intl.NumberFormat(locale).format(value);
  } catch {
    return String(value);
  }
}

/** Split `one {…} other {…}` branches at depth 0. */
function parseBranches(body: string): { key: string; text: string }[] {
  const out: { key: string; text: string }[] = [];
  const re = /([A-Za-z0-9_=]+)\s*\{/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(body)) !== null) {
    const key = m[1] ?? "";
    let depth = 1;
    let i = re.lastIndex;
    for (; i < body.length && depth > 0; i++) {
      const ch = body[i];
      if (ch === "{") depth++;
      else if (ch === "}") depth--;
    }
    out.push({ key, text: body.slice(re.lastIndex, i - 1) });
    re.lastIndex = i;
  }
  return out;
}

function pickPlural(
  branches: { key: string; text: string }[],
  count: number,
  locale: string,
): string | null {
  let category: string;
  try {
    category = new Intl.PluralRules(locale).select(count);
  } catch {
    category = count === 1 ? "one" : "other";
  }
  for (const keyword of [`=${count}`, category, "other"]) {
    const hit = branches.find((b) => b.key === keyword);
    if (hit !== undefined) return hit.text.replace(/#/g, () => formatNumber(count, locale));
  }
  return null;
}

/**
 * Format the ICU subset. Supports nested plain `{var}` after plural/select
 * resolution (one level of block args). Unknown constructs pass through
 * untouched — full syntax arrives with Lingui (t3/t4).
 */
export function formatMessage(
  template: string,
  vars: MessageVars = {},
  locale: string = DEFAULT_LOCALE,
): string {
  // Resolve the first {name, plural|select, …} block per pass; nested blocks
  // inside branch text resolve on later passes.
  let out = template;
  const blockRe = /\{([A-Za-z0-9_]+)\s*,\s*(plural|select)\s*,/;
  for (let guard = 0; guard < 10; guard++) {
    const m = blockRe.exec(out);
    if (m?.[1] === undefined || m?.[2] === undefined || m.index === undefined) break;
    const name = m[1];
    const kind = m[2];
    let depth = 0;
    let end = -1;
    for (let i = m.index; i < out.length; i++) {
      if (out[i] === "{") depth++;
      else if (out[i] === "}") {
        depth--;
        if (depth === 0) {
          end = i;
          break;
        }
      }
    }
    if (end === -1) break;
    const body = out.slice(m.index + m[0].length, end);
    const branches = parseBranches(body);
    let replacement: string | null = null;
    const value = vars[name];
    if (kind === "plural") {
      const count = typeof value === "number" ? value : Number(value);
      if (Number.isFinite(count)) replacement = pickPlural(branches, count, locale);
    } else {
      const key = String(value ?? "");
      replacement =
        branches.find((b) => b.key === key)?.text ??
        branches.find((b) => b.key === "other")?.text ??
        null;
    }
    // Unresolvable (missing var / no `other`) → leave the block as-is.
    out = out.slice(0, m.index) + (replacement ?? out.slice(m.index, end + 1)) + out.slice(end + 1);
    if (replacement === null) break;
  }
  return out.replace(/\{([A-Za-z0-9_]+)\}/g, (whole, name: string) => {
    const value = vars[name];
    return value === undefined ? whole : String(value);
  });
}

export interface I18n {
  readonly locale: Locale;
  readonly catalog: Catalog;
  readonly english: Catalog;
  t(id: string, fallback: string, vars?: MessageVars): string;
}

export function createI18nInstance(locale: Locale, catalog: Catalog, english: Catalog): I18n {
  return {
    locale,
    catalog,
    english,
    t(id: string, fallback: string, vars: MessageVars = {}): string {
      const activePseudo = isPseudoLocale(locale) ? locale : null;
      const template = activePseudo !== null ? fallback : (catalog[id] ?? fallback);
      const formatted = formatMessage(template, vars, activePseudo ?? DEFAULT_LOCALE);
      return activePseudo !== null ? pseudoLocalize(formatted, activePseudo) : formatted;
    },
  };
}

export interface I18nController {
  readonly i18n: I18n;
  setLocale(next: SupportedLocale | PseudoLocale): Promise<void>;
}

function readCookie(): string {
  if (typeof document === "undefined") return "";
  const found = document.cookie
    .split(";")
    .map((c) => c.trim())
    .find((c) => c.startsWith(`${LOCALE_COOKIE}=`));
  return found === undefined ? "" : decodeURIComponent(found.slice(LOCALE_COOKIE.length + 1));
}

function navigatorLocales(): string[] {
  if (typeof navigator === "undefined" || !Array.isArray(navigator.languages)) return [];
  return navigator.languages.filter((l): l is string => typeof l === "string");
}

/**
 * Client bootstrap. Starts synchronous in English (deliberate: inferring
 * pre-mount without server catalogs causes hydration mismatch — contract
 * §7b), then activates the resolved locale. Generation-guarded against
 * out-of-order loads. Pseudo-locale requests apply the transform with no fetch.
 */
export async function createI18n(options: I18nOptions = {}): Promise<I18nController> {
  const loadCatalog = options.loadCatalog ?? defaultLoadCatalog;
  const english: Catalog = await loadCatalog(DEFAULT_LOCALE);
  let current: I18n = createI18nInstance(DEFAULT_LOCALE, english, english);
  let generation = 0;

  if (options.initialMessages !== undefined) {
    const { locale, catalog } = options.initialMessages;
    if (isSupportedLocale(locale)) current = createI18nInstance(locale, catalog, english);
  }

  async function setLocale(next: SupportedLocale | PseudoLocale): Promise<void> {
    const my = ++generation;
    if (isPseudoLocale(next)) {
      if (my !== generation) return;
      current = createI18nInstance(next, {}, english);
      return;
    }
    if (!isSupportedLocale(next)) next = DEFAULT_LOCALE;
    const catalog = next === DEFAULT_LOCALE ? english : await loadCatalog(next);
    if (my !== generation) return; // stale request loses
    current = createI18nInstance(next, catalog, english);
  }

  // Auto-activate post-construction (post-mount on clients).
  const explicit = readCookie();
  const resolved = resolveLocale(explicit !== "" ? [explicit, ...navigatorLocales()] : navigatorLocales());
  if (current.locale !== resolved) await setLocale(resolved);

  return {
    get i18n(): I18n {
      return current;
    },
    setLocale,
  };
}

export { DEFAULT_LOCALE, LOCALE_COOKIE, PSEUDO_LOCALES, resolveLocale };
