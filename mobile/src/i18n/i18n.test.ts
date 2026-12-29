/**
 * t3 i18n unit tests (pure logic; no RN rendering).
 * Run: `tsx --test src/i18n/i18n.test.ts` (also in `pnpm test`).
 */
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  DEFAULT_LOCALE,
  LOCALE_ALIASES,
  SUPPORTED_LOCALES,
  isSupportedLocale,
  normalizeLocale,
  resolveLocale,
} from "./locales";
import { CATALOG_LOADERS, enCatalog, loadCatalog } from "./catalog";
import { inferLocale } from "./localeStorage";
import { toSpeechLang } from "./speech";
import { formatCurrency, formatDate, formatDueDate, formatNumber } from "./useFormat";
import { dueLabelLocalized, shortAgeLocalized } from "../tasks/types";
import { dictationFailureLocalized } from "../features/chat/dictationText";

const t = (id: string, fallback: string, values?: Record<string, string | number>): string => {
  let out = fallback;
  for (const [k, v] of Object.entries(values ?? {})) out = out.replaceAll(`{${k}}`, String(v));
  // Minimal ICU plural for test fallbacks: pick `other` branch.
  const m = /\{count, plural, one \{(.*?)\} other \{(.*?)\}\}/s.exec(out);
  if (m?.[1] !== undefined && m?.[2] !== undefined) {
    const count = Number(values?.count ?? 0);
    const pick = count === 1 ? m[1] : m[2];
    out = out.replace(m[0], pick.replaceAll("#", String(count)));
  }
  void id;
  return out;
};

test("locale contract mirrors t2 (11 supported set locales, en default)", () => {
  assert.deepEqual([...SUPPORTED_LOCALES], [
    "en", "es", "fr", "de", "pt-BR", "ja", "ko", "zh-CN", "zh-TW", "ru", "tr",
  ]);
  assert.equal(DEFAULT_LOCALE, "en");
  assert.equal(isSupportedLocale("pt-BR"), true);
  assert.equal(isSupportedLocale("pt"), false);
  assert.equal(LOCALE_ALIASES["pt"], "pt-BR");
  assert.equal(LOCALE_ALIASES["zh-hant"], "zh-TW");
});

test("normalizeLocale handles aliases, case, underscores", () => {
  assert.equal(normalizeLocale("pt"), "pt-BR");
  assert.equal(normalizeLocale("pt-BR"), "pt-BR");
  assert.equal(normalizeLocale("pt_BR"), "pt-BR");
  assert.equal(normalizeLocale("zh"), "zh-CN");
  assert.equal(normalizeLocale("zh-Hant"), "zh-TW");
  assert.equal(normalizeLocale("zh_HK"), "zh-TW");
  assert.equal(normalizeLocale("zh-Hans"), "zh-CN");
  // Real expo-localization script+region tags (iOS reports these).
  assert.equal(normalizeLocale("zh-Hant-TW"), "zh-TW");
  assert.equal(normalizeLocale("zh-Hans-CN"), "zh-CN");
  assert.equal(normalizeLocale("es-MX"), "es");
  assert.equal(normalizeLocale("fr-CA"), "fr");
  assert.equal(normalizeLocale("xx"), null);
  assert.equal(normalizeLocale(""), null);
});

test("resolveLocale prefers explicit choice, falls back to en", () => {
  assert.equal(resolveLocale(["pt-BR", "es"]), "pt-BR");
  assert.equal(resolveLocale(["xx", "fr"]), "fr");
  assert.equal(resolveLocale(["xx"]), "en");
  assert.equal(resolveLocale([]), "en");
});

test("inferLocale: persisted > device > en", () => {
  assert.equal(inferLocale("fr", ["es"]), "fr");
  assert.equal(inferLocale(null, ["es-ES", "en-US"]), "es");
  assert.equal(inferLocale(null, ["zh-Hant-TW"]), "zh-TW");
  assert.equal(inferLocale(null, []), "en");
  assert.equal(inferLocale("pt", ["es"]), "pt-BR");
});

test("toSpeechLang maps canonical locales to recognizer tags", () => {
  assert.equal(toSpeechLang("en"), "en-US");
  assert.equal(toSpeechLang("pt-BR"), "pt-BR");
  assert.equal(toSpeechLang("zh-CN"), "zh-CN");
  assert.equal(toSpeechLang("zh-TW"), "zh-TW");
  assert.equal(toSpeechLang("ru"), "ru-RU");
  assert.equal(toSpeechLang("tr"), "tr-TR");
});

test("en catalog is bundled with stable IDs + English defaults", () => {
  assert.ok(Object.keys(enCatalog).length > 50);
  assert.equal(enCatalog["settings.title"], "Settings");
  assert.equal(
    enCatalog["chat.dictation.microphone-needed"],
    "Dictation needs the microphone and speech recognition. Turn them on for {appName} in Settings.",
  );
  assert.match(enCatalog["tasks.due-count"] ?? "", /\{count, plural/);
  for (const [id, msg] of Object.entries(enCatalog)) {
    assert.ok(id.length > 0 && msg.length > 0, `empty entry ${id}`);
  }
});

test("catalog loaders cover all 11 locales (static dynamic-import table)", () => {
  assert.deepEqual(Object.keys(CATALOG_LOADERS).sort(), [...SUPPORTED_LOCALES].sort());
});

test("loadCatalog resolves en + sparse targets (fallback to English)", async () => {
  const en = await loadCatalog("en");
  assert.equal(en["settings.title"], "Settings");
  const es = await loadCatalog("es");
  assert.equal(es["settings.title"], "Ajustes");
  // es/ja fully translated (M9/M11); remaining sparse locales fall back.
  assert.equal(es["settings.subtitle"], "Preferencias para tu espacio de trabajo móvil.");
  const ja = await loadCatalog("ja");
  assert.equal(ja["settings.title"], "設定");
  assert.equal(ja["settings.subtitle"], "モバイルワークスペースの設定です。");
});

test("useFormat helpers take an explicit locale (never ambient)", () => {
  assert.equal(formatNumber(1234567, "en-US"), "1,234,567");
  assert.notEqual(formatNumber(1234567, "de-DE"), formatNumber(1234567, "en-US"));
  assert.match(formatCurrency(0.42, "en-US"), /\$0\.42/);
  assert.match(formatCurrency(1204, "en-US"), /\$1,204/);
  assert.ok(formatDate(new Date(2026, 2, 4), "en-US", { month: "short", day: "numeric" }).length > 0);
  assert.ok(formatDueDate(Date.now(), "en-US").length > 0);
});

test("dueLabelLocalized uses catalog IDs with explicit locale dates", () => {
  const now = new Date(2026, 5, 10, 12).getTime();
  const fmt = (at: number, loc: string): string => `D${at}-${loc}`;
  assert.equal(dueLabelLocalized(now, now, "en", t, fmt), "Due today");
  assert.equal(dueLabelLocalized(now + 86_400_000, now, "en", t, fmt), "Due tomorrow");
  assert.equal(dueLabelLocalized(now - 86_400_000, now, "en", t, fmt), "Due yesterday");
  assert.match(dueLabelLocalized(now - 3 * 86_400_000, now, "en", t, fmt), /Overdue 3 days/);
  assert.match(dueLabelLocalized(now + 3 * 86_400_000, now, "en", t, fmt), /Due in 3 days/);
  assert.match(dueLabelLocalized(now + 30 * 86_400_000, now, "en", t, fmt), /^Due D/);
});

test("shortAgeLocalized keeps English shape via catalog", () => {
  const now = Date.now();
  assert.equal(shortAgeLocalized(now - 10_000, now, t), "just now");
  assert.equal(shortAgeLocalized(now - 5 * 60_000, now, t), "5m");
  assert.equal(shortAgeLocalized(now - 3 * 3_600_000, now, t), "3h");
  assert.equal(shortAgeLocalized(now - 2 * 86_400_000, now, t), "2d");
});

test("dictationFailureLocalized: null stays null, placeholders intact", () => {
  assert.equal(dictationFailureLocalized("no-speech", t), null);
  assert.match(dictationFailureLocalized("not-allowed", t) ?? "", /Dragent in Settings/);
  assert.match(
    dictationFailureLocalized("not-allowed", t, "MyApp") ?? "",
    /for MyApp in Settings/,
  );
  assert.ok((dictationFailureLocalized("busy", t) ?? "").length > 0);
});
