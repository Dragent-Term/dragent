/**
 * Skeleton self-test (node, no test framework): proves the contract behaviors
 * in locales.ts / runtime.ts. Run via `npm run test:runtime` (tsx, which
 * resolves the extensionless bundler-style imports). Not a product test
 * suite — t7 owns that.
 */
import {
  LOCALE_ALIASES,
  SUPPORTED_LOCALES,
  isSupportedLocale,
  normalizeLocale,
  parseAcceptLanguage,
  resolveLocale,
  resolveLocaleWithPseudo,
  resolveRequestLocale,
} from "./locales";
import { createI18nInstance, formatMessage, pseudoLocalize } from "./runtime";

// Minimal assert helper: keeps this package dependency-free (only
// typescript is needed for the typecheck+compile step).
function fail(message: string): never {
  throw new Error(`assertion failed: ${message}`);
}
function equal<T>(actual: T, expected: T, label = "equal"): void {
  if (actual !== expected) fail(`${label}: got ${JSON.stringify(actual)}, want ${JSON.stringify(expected)}`);
}
function deepEqual<T>(actual: T, expected: T, label = "deepEqual"): void {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) {
    fail(`${label}: got ${JSON.stringify(actual)}, want ${JSON.stringify(expected)}`);
  }
}
function match(actual: string, re: RegExp, label = "match"): void {
  if (!re.test(actual)) fail(`${label}: ${JSON.stringify(actual)} does not match ${re}`);
}
function ok(value: unknown, label = "ok"): void {
  if (!value) fail(`${label}: falsy`);
}

// --- locale list: supported set as BCP-47, exact order matters for snapshots ---
deepEqual(
  [...SUPPORTED_LOCALES],
  ["en", "es", "fr", "de", "pt-BR", "ja", "ko", "zh-CN", "zh-TW", "ru", "tr"],
);
equal(SUPPORTED_LOCALES.length, 11);

// --- aliases ---
equal(normalizeLocale("pt"), "pt-BR");
equal(normalizeLocale("zh"), "zh-CN");
equal(normalizeLocale("zh-Hant"), "zh-TW");
equal(normalizeLocale("zh_HK"), "zh-TW");
equal(normalizeLocale("zh-Hans"), "zh-CN");
equal(normalizeLocale("es-MX"), "es");
equal(normalizeLocale("fr-CA"), "fr");
// Script subtag never prefix-matches: zh-Hant is zh-TW, not zh-CN.
ok(normalizeLocale("zh-Hant") !== "zh-CN");
equal(normalizeLocale("xx"), null);
equal(normalizeLocale(""), null);
ok(!isSupportedLocale("pt") && !isSupportedLocale("zh-Hant"));
ok(LOCALE_ALIASES["pt"] === "pt-BR");

// --- resolution precedence ---
equal(resolveLocale(["fr-CA", "es"]), "fr");
equal(resolveLocale(["xx", "ja"]), "ja");
equal(resolveLocale([]), "en");
equal(resolveLocale(["xx"]), "en");
equal(resolveLocale(["en-XA", "fr"]), "fr"); // pseudo never via resolveLocale
equal(resolveLocaleWithPseudo(["en-XA", "fr"]), "en-XA");
equal(resolveLocaleWithPseudo(["fr", "en-XA"]), "fr");

// --- Accept-Language + request resolution ---
deepEqual(parseAcceptLanguage("fr-CA, fr;q=0.8, en;q=0.5"), ["fr-CA", "fr", "en"]);
deepEqual(parseAcceptLanguage("zh-TW;q=0.9, zh;q=0.8"), ["zh-TW", "zh"]);
deepEqual(parseAcceptLanguage(""), []);
deepEqual(resolveRequestLocale("de", "fr", "es"), { locale: "de", source: "choice" });
deepEqual(resolveRequestLocale(null, "pt", "es"), { locale: "pt-BR", source: "cookie" });
deepEqual(resolveRequestLocale(null, "xx", "ja;q=0.9"), { locale: "ja", source: "header" });
deepEqual(resolveRequestLocale(null, null, null), { locale: "en", source: "fallback" });

// --- formatting: ICU subset ---
equal(formatMessage("Hello {name}!", { name: "Ada" }), "Hello Ada!");
equal(formatMessage("Hello {name}!"), "Hello {name}!"); // missing var passes through
equal(
  formatMessage("{count, plural, one {# task due} other {# tasks due}}", { count: 1 }),
  "1 task due",
);
equal(
  formatMessage("{count, plural, one {# task due} other {# tasks due}}", { count: 5 }),
  "5 tasks due",
);
equal(
  formatMessage("{count, plural, one {# tâche} few {# tâches} many {# tâches} other {# tâches}}", {
    count: 2,
  }, "ru"),
  "2 tâches", // ru few-branch reached via Intl.PluralRules
);
equal(
  formatMessage("{v, select, a {A} other {B}}", { v: "a" }),
  "A",
);
equal(
  formatMessage("{v, select, a {A} other {B}}", { v: "zzz" }),
  "B",
);

// --- t(): catalog → fallback, pseudo transform ---
const en = { "settings.title": "Settings" };
const es = { "settings.title": "Ajustes" };
const tEs = createI18nInstance("es", es, en);
equal(tEs.t("settings.title", "Settings"), "Ajustes");
equal(tEs.t("missing.id", "Fallback {x}", { x: 7 }), "Fallback 7"); // missing → English
equal(createI18nInstance("es", {}, en).t("settings.title", "Settings"), "Settings");

const tXa = createI18nInstance("en-XA", {}, en);
match(tXa.t("settings.title", "Settings"), /^⟦.*⟧$/);
ok(!tXa.t("settings.title", "Settings").includes("Settings")); // accented

// --- pseudo-localization unit ---
ok(pseudoLocalize("ab", "en-XA").length > "ab".length); // expansion padding
match(pseudoLocalize("ab", "en-XB"), /^⟦.*⟧$/);

console.log("runtime.test: all assertions passed");
