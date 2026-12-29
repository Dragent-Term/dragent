/**
 * Recognizer locale for speech input (contract §7a).
 *
 * Both `useDictation.start()` and `useVoiceConversation.start()` must pass
 * the SAME resolved `lang` (today only dictation does — audit §1a). This
 * helper is the single mapping from our canonical BCP-47 set to the
 * recognizer's expected tags.
 *
 * v1 passthrough with region defaults matching desktop `recognizer_locale()`:
 * bare codes expand to their primary region (en→en-US, …). t5 adds
 * ru→ru-RU, tr→tr-TR, zh-TW/zh-Hant→zh-TW coverage on the desktop side;
 * mobile passes the tags through here so OS fallback applies until then.
 */
import type { SupportedLocale } from "./locales";

const SPEECH_LANG: Record<SupportedLocale, string> = {
  en: "en-US",
  es: "es-ES",
  fr: "fr-FR",
  de: "de-DE",
  "pt-BR": "pt-BR",
  ja: "ja-JP",
  ko: "ko-KR",
  "zh-CN": "zh-CN",
  "zh-TW": "zh-TW",
  ru: "ru-RU",
  tr: "tr-TR",
};

export function toSpeechLang(locale: SupportedLocale): string {
  return SPEECH_LANG[locale] ?? "en-US";
}
