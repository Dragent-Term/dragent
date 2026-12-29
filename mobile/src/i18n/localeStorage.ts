/**
 * Persisted locale choice (contract §6.1–6.2, §8).
 *
 * Precedence: explicit choice (this store) > device locale > en.
 * Stored values are always canonical BCP-47 (`pt-BR`, `zh-CN`, …) — never
 * aliases (`pt`, `zh`). Injectable storage keeps this testable without
 * AsyncStorage.
 */
import { DEFAULT_LOCALE, normalizeLocale, resolveLocale, type SupportedLocale } from "./locales";
import { getDeviceLocales } from "./deviceLocale";

export const LOCALE_STORAGE_KEY = "dragent.locale.v1";

export interface LocaleStore {
  getItem(key: string): Promise<string | null>;
  setItem(key: string, value: string): Promise<void>;
  removeItem?(key: string): Promise<void>;
}

function defaultStore(): LocaleStore | null {
  try {
    // eslint-disable-next-line @typescript-eslint/no-require-imports
    const mod = require("@react-native-async-storage/async-storage") as {
      default?: LocaleStore;
    };
    return mod.default ?? null;
  } catch {
    return null;
  }
}

/** Explicit choice, normalized — null when unset/unknown (falls through). */
export async function loadPersistedLocale(store?: LocaleStore): Promise<SupportedLocale | null> {
  const storage = store ?? defaultStore();
  if (!storage) return null;
  try {
    const raw = await storage.getItem(LOCALE_STORAGE_KEY).catch(() => null);
    if (!raw) return null;
    return normalizeLocale(raw);
  } catch {
    return null;
  }
}

export async function persistLocale(locale: SupportedLocale, store?: LocaleStore): Promise<void> {
  const storage = store ?? defaultStore();
  if (!storage) return;
  try {
    await storage.setItem(LOCALE_STORAGE_KEY, locale);
  } catch {
    // Best-effort: the in-memory activation still applies.
  }
}

/**
 * inferLocale per contract §6: persisted setting > device locale(s) > en.
 * Pass explicit `persisted` to avoid a storage round-trip when the caller
 * already loaded it; pass `deviceLocales` in tests to avoid native modules.
 */
export function inferLocale(
  persisted: SupportedLocale | string | null | undefined,
  deviceLocales?: readonly string[],
): SupportedLocale {
  const explicit = typeof persisted === "string" ? normalizeLocale(persisted) : null;
  if (explicit) return explicit;
  const device = deviceLocales ?? getDeviceLocales();
  if (device.length > 0) return resolveLocale(device);
  return DEFAULT_LOCALE;
}
