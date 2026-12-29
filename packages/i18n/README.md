# @dragent/i18n — shared contract skeleton

Authoritative spec: `docs/design/i18n/contract.md`.

## Layout

- `locales.ts` — `SUPPORTED_LOCALES`, `DEFAULT_LOCALE`, `LOCALE_COOKIE`,
  own-language labels, aliases, `resolveLocale`, `Accept-Language` parsing.
- `runtime.ts` — lazy `CATALOG_LOADERS`, `t()` with English fallback,
  ICU-subset `formatMessage`, `en-XA`/`en-XB` pseudo-localization.
- `lingui.config.ts` — extraction stub for t3/t4 (deps not installed yet).
- `locales/<locale>/messages.po` — canonical source (`en`) + sparse targets.
- `locales/<locale>/messages.json` — compiled artifacts. **Do not hand-edit**;
  refresh with `npm run i18n:compile`. Committed so typecheck works offline.

## Commands (run from this dir)

```sh
pnpm run i18n:check    # gate: tsc + check.py + runtime self-test
pnpm run i18n:compile  # python3 ../../scripts/i18n/compile.py --write
```

Order matters: `i18n:compile` must run before `tsc` on a fresh checkout only
if the committed JSONs were deleted; normally they are present.

## Adding a string (until Lingui extraction lands in t3/t4)

1. Add one `msgctxt` entry to `locales/en/messages.po` (intent-named ID).
2. Use `t("<id>", "<same English>")` from `runtime.ts` (see `*/proof.ts` files).
3. `npm run i18n:compile && npm run i18n:check`.
4. Leave target POs sparse — translators fill `msgstr` + clear `fuzzy`.
