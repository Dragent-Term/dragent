/**
 * Proof of the i18n contract on mobile (t2). NOT wired into navigation —
 * t3 adds the provider, Lingui deps, and migrates real strings.
 *
 * Uses only @dragent/i18n runtime `t()` (no new deps): catalog lookup by
 * stable msgctxt with English fallback. Future shape (t3):
 *   <Trans id="settings.title" message="Settings" />
 *   const { i18n } = useLingui(); i18n.t({ id, message })
 * plus I18nProvider(deferUntilReady) and a shared `lang` for both
 * useDictation.start() and useVoiceConversation.start() (contract §7a).
 */
import { createI18nInstance } from "../../../packages/i18n/runtime";

// English-fallback instance: what the UI renders before the catalog loads,
// and for every still-untranslated entry (contract §4).
const i18n = createI18nInstance("en", {}, {});

/** Settings screen title (today: mobile/src/features/settings/SettingsScreen.tsx). */
export function settingsTitle(): string {
  return i18n.t("settings.title", "Settings");
}

/** Push opt-in row (today: mobile/src/notifications/NotificationAsk.tsx). */
export function enableNotificationsLabel(): string {
  return i18n.t("notifications.enable", "Turn on notifications");
}

/** Dictation failure copy with a named placeholder (today: dictationText.ts). */
export function microphoneNeeded(appName: string): string {
  return i18n.t("chat.dictation.microphone-needed",
    "Dictation needs the microphone and speech recognition. Turn them on for {appName} in Settings.",
    { appName });
}
