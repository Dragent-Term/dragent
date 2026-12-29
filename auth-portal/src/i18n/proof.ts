/**
 * Proof of the i18n contract on auth-portal (t2). NOT wired into routes —
 * t4 adds the same RSC preload/bind + client-provider pattern as marketing
 * (contract §7b), plus <html lang> from the resolved locale.
 *
 * Auth copy is high-stakes (sign-in errors, billing gating): t6 keys the
 * small displayed server-error set as serverError.<router>.<name> and the
 * portal renders them from its own catalog with English fallback.
 * Emails stay English (contract §11) — never add smtp.go copy here.
 */
import { createI18nInstance } from "../../../packages/i18n/runtime";

const i18n = createI18nInstance("en", {}, {});

/** Account/settings surface title. */
export function settingsTitle(): string {
  return i18n.t("settings.title", "Settings");
}

/** Notification preference row (dashboard settings). */
export function enableNotificationsLabel(): string {
  return i18n.t("notifications.enable", "Turn on notifications");
}

/** Placeholder-bearing help copy shape (cf. login page placeholders). */
export function microphoneNeeded(appName: string): string {
  return i18n.t(
    "chat.dictation.microphone-needed",
    "Dictation needs the microphone and speech recognition. Turn them on for {appName} in Settings.",
    { appName },
  );
}
