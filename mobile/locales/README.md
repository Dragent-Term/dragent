# Mobile native surfaces — audit + rebuild rule

Contract: docs/design/i18n/contract.md §§7a, 11.

## What lives here

`mobile/locales/<locale>.json` is the Expo `locales` map for **system-owned
strings that JS can never reach** (app name, permission sheets, localized
push titles). Shape per Expo `guides/localization` (verified Dec 2026):

```json
{
  "ios": {
    "CFBundleDisplayName": "…",
    "NSCameraUsageDescription": "…",
    "NSMicrophoneUsageDescription": "…",
    "NSPhotoLibraryUsageDescription": "…",
    "NSSpeechRecognitionUsageDescription": "…"
  },
  "android": { "app_name": "…" }
}
```

- `en.json` is full (matches today's `app.json` English copy).
- Other locales are sparse (`{ "ios": {}, "android": {} }`): missing keys
  fall back to the `app.json`/plugin English defaults. Translators fill
  them; sparse is normal, not broken (same rule as JS catalogs, §4).
- JS canonical keys (`pt-BR`, `zh-CN`, `zh-TW`) are used for file names.
  During prebuild Expo writes `InfoPlist.strings` for the matching locale;
  iOS normalizes `zh-CN`→Hans / `zh-TW`→Hant. If store review ever requires
  explicit `zh-Hans`/`zh-Hant` entries, add them as aliases pointing at the
  same content (CJK locales use Hans/Hant natively — see below).

## Audited permission copy (today's English, the `en.json` source)

| Surface | Key | Current English |
|---|---|---|
| iOS `infoPlist` | `NSPhotoLibraryUsageDescription` | Dragent only opens your photo library if you choose an image to send to your agent. |
| iOS `infoPlist` | `NSSpeechRecognitionUsageDescription` | Dragent turns what you say into text in the message box. Recognition runs on this iPhone when it can. |
| iOS `infoPlist` | `NSMicrophoneUsageDescription` | Dragent uses the microphone when you tap the mic, so you can speak a message to your agent instead of typing it. |
| `expo-camera` plugin | `cameraPermission` → `NSCameraUsageDescription` | Allow Dragent to scan the pairing QR code from your desktop. |
| `expo-speech-recognition` plugin | `microphonePermission` → `NSMicrophoneUsageDescription` | (same mic sentence as above) |
| `expo-speech-recognition` plugin | `speechRecognitionPermission` → `NSSpeechRecognitionUsageDescription` | (same speech sentence as above) |
| `expo-image-picker` plugin | `photosPermission` → `NSPhotoLibraryUsageDescription` | (same photo sentence as above) |
| Android | `app_name` | Dragent |

No `NSPhotoLibraryAddUsageDescription` today (read-only picker). `CFBundleAllowMixedLocalizations: true` is set so per-app language follows these files.

## What is NOT here (separate release train)

- **NSE placeholders stay English in v1**: `mobile/plugins/e2ee-nse/ios/DragentPushHandler.swift:25` (`"An agent needs you"`) and `android/DragentPushHandler.kt` are pre-decrypt fallbacks rendered without JS. The decrypted client-side copy localizes; the placeholder does not (contract §7a, §11).
- **Emails/push payloads/logs**: English by construction (§11).
- **`.lproj` needs**: prebuild generates `<locale>.lproj/InfoPlist.strings` (+ `Localizable.strings` when `ios.Localizable.strings` is present) from these files. No hand-edited `.lproj` in the repo.

## Rebuild rule — native changes are NEVER OTA

> Editing anything in `mobile/locales/`, `app.json` (`name`, `ios.infoPlist`, `locales`, plugin permission copy), or any `plugins/*/app.plugin.js` native projection **requires a new native build** (`eas build` / `expo run:ios|android`). An OTA update (`eas update`) cannot change them — the OS reads them before JS runs.

JS catalog changes (`mobile/src/i18n/locales/*.json`, PO sources) ship via normal JS updates; native copy does not.

## Locale directory pattern followed

supported-set `mobile/app.json` declares `locales` for `en, zh-Hans, zh-Hant, ja, ko, es, fr, pt-BR, ru, tr, de` with `CFBundleAllowMixedLocalizations` + `expo-localization` `supportedLocales`, and per-locale JSONs with root-level `NS*UsageDescription` keys overriding plugin defaults at prebuild. This directory follows the same shape, using the contract's BCP-47 canonical keys (aliases documented above).
