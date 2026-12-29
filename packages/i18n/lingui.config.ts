/**
 * Lingui extraction stub for t3 (mobile) / t4 (web). NOT wired yet: the
 * @lingui/* deps are deliberately absent until those tasks add them, so this
 * file is documentation + the future config shape. It must stay in sync with
 * SUPPORTED_LOCALES in locales.ts (checked by scripts/i18n/check.py).
 *
 * When t3/t4 integrate Lingui:
 * 1. Add deps: @lingui/core @lingui/react @lingui/macro (+ macro babel/SWC
 *    config per Expo SDK 58 / Next 16).
 * 2. Point `catalogs.include` at the migrated source trees below.
 * 3. `lingui extract --clean --overwrite && lingui compile --strict` must
 *    replace the hand-maintained locales/en/messages.po as the en source.
 * 4. Add the compiled-IDs gate (React Compiler hazard, contract §12):
 *    build every macro file both ways and fail on extraction/compile
 *    mismatch — otherwise pages silently render raw IDs.
 */
export const linguiStub = {
  sourceLocale: "en",
  locales: [
    "en",
    "es",
    "fr",
    "de",
    "pt-BR",
    "ja",
    "ko",
    "zh-CN",
    "zh-TW",
    "ru",
    "tr",
  ],
  format: "po",
  orderBy: "message",
  catalogs: [
    {
      path: "packages/i18n/locales/{locale}/messages",
      include: [
        // t3: "mobile/app", "mobile/src",
        // t4: "marketing/src", "auth-portal/src",
        // Later: shared UI packages as they gain Trans/t usage.
      ],
      exclude: ["**/*.test.*", "**/*.stories.*", "**/node_modules/**"],
    },
  ],
} as const;
