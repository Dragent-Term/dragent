# Design system — colour, surfaces, states

How colour works in this app, as implemented. The model follows the
reference chrome this app's themes are derived from (Codex-style seed
themes rendered through shared recipes): every colour in the UI is a
role derived from four inputs — **surface**, **ink**, **accent**, and
**contrast** — plus a window-material choice (solid / translucent).
Components never pick raw hex values; they pick roles.

## 1. Colour tokens

Defined in `Theme` (`crates/dragent_viewer/src/theme.rs`). `s` below is
the normalised contrast strength (0.60 dark / 0.45 light at baseline
contrast; the built-in dark/light themes carry contrast 0, giving
s ≈ −0.70 dark / −0.53 light, clamped per-recipe as noted).

| Role | Dark recipe | Light recipe | Used for |
|---|---|---|---|
| `surface()` (primary) | theme background | theme background | Base every tone mixes from |
| `ink()` | theme foreground, opaque | theme foreground, opaque | Text/icons lift toward it |
| `surface_under` → `window_background()` | surface → black 16% (+(contrast−60)·0.0015) | surface → ink 4% (+(contrast−45)·0.0012) | Window body behind panes, margins/gaps |
| `content_tone()` → `content_background()`, `pane_surface()` | **surface** | **surface** | Panes, pages, terminal cells, settings content |
| `sidebar_tone()` → `sidebar_background()` | **surface** | **surface** | Left sidebar, settings nav, header left segment |
| `panel()` → `panel_background()` | surface → ink 3%+3%·s | surface → white 18%+0.8%·s | Cards, right sidebar ground |
| `elevated_primary()` → `sidebar_menu_background()` via `popover_background()` | surface → ink 8%+8%·s | surface → white 16%+12%·s | Popovers, menus, modals |
| `surface_1()` (control) | surface → ink 6%+5%·s | surface → white 9%+4%·s | Inputs, chips, composer (dark) |
| `surface_2()` | elevated primary | surface → white 8%+8%·s (elevated secondary) | Hover fills, tiles, raised chips |
| `surface_3()` | surface_2 → ink 7%+5%·s | surface → white 16%+12%·s | Pressed/strongest raised fill |
| `outline()` | surface → ink 10%+4%·s | surface → ink 9%+4%·s | Hairlines, control borders |
| `border()` | surface → ink 16%+6%·s | surface → ink 9%+6%·s | Panel dividers, header rules |
| `editor_background()` | surface → ink 7% | surface → white 12% | Editor/code surface, diff rows |
| `muted_background()` | surface → ink 2%+2%·s | surface → ink 4% | Skeleton base, quiet wells |
| `app_rail_background()` | content tone (see §7) | content tone | Icon rail shell |
| `app_rail_edge()` | content tone → white 9% | content tone → black 10% | Rail hairline, tray junction |
| Accent fills (`accent_bg`, `accent_overlay`, …) | black → accent 20%+8%·s … | surface → accent 11%+4%·s … | Badges, progress, checked states |

Text/icon tones are ink alpha mixes (composited by the renderer):
primary 100%, secondary `0.65 + 0.10·s`, tertiary `0.45 + max(s, 0.45)·0.10`
(light) / `0.42 + 0.13·s` (dark), icon primary dark `0.82 + 0.14·s` /
light 100%, icon secondary/tertiary mirror text secondary/tertiary.

Brand/status hues (diff added/removed, warning, agent marks) are theme
semantic colours, not derived washes; file-type and provider-mark
palettes are deliberately fixed (they identify external things).

## 2. Surfaces

| Surface | Colour | Notes |
|---|---|---|
| Window body | `window_background()` (under-surface; glass coat in whole-window translucency) | Visible only in margins/gaps around panes |
| Sidebar (left), settings nav | `sidebar_background()`: panel tone solid; clear over the coat in whole-window glass; coat colour at material alpha in sidebar-only | Panel block reads one step above content |
| Tray (bottom status bar) | `app_rail_background()` — always the rail shell tone | Same colour as the icon trail in every material |
| Content / panes / pages | `content_background()` = primary surface | Terminal cells use the theme background (= surface) |
| Right sidebar | `panel_background()` root; sections may use content/surface tones | Slightly lifted from primary |
| Cards | `panel_background()` | Settings cards use faint ink washes over the page surface |
| Editor / diff | `editor_background()` | Lifted a fixed step from primary |
| Composer | `composer_background()`: dark = control (surface_1), light = control | One step raised from content |
| Popover / menu | `popover_background()` (elevated primary; raised glass in whole-window translucency, §7) | Modals use the solid elevated tone in every material |
| Modal / dialog | `solid_background()` family (opaque elevated/content) | Never translucent, in any material |
| Tray (bottom status bar) | `content_background()` | Same tone as header strip and rail shell |

The stacking rule: **one primary surface everywhere, the
under-surface only behind the panes, panel/elevated lifts for raised
things, hairlines (not tone changes) for separation.**

## 3. Text

| Tier | Colour | Rule |
|---|---|---|
| Primary | ink 100% (`main_text`) | Body copy, labels, headings, input text, selected rows |
| Secondary | ink `0.65 + 0.10·s` (`sub_text`) | Descriptions, hints, meta, resting chrome buttons/icons |
| Tertiary | ink `0.45 + max(s,0.45)·0.10` (light) / `0.42 + 0.13·s` (dark) (`disabled_text`) | Chrome labels, placeholders, trailing meta, glyphs — never stacked with extra opacity |
| Accent | accent (light) / accent brightened toward white (dark, `accent_text` family) | Links, current markers, switch/slider fills |
| Inverse | surface on ink fills; ink on accent fills via `accent_text()` contrast pick | Primary buttons, badges on solid fills |

## 4. Interaction states

- **Hover**: ink wash — sidebar/header rows `sidebar_row_hover`
  (ink 6%+3%·s dark / 3% light over sidebar tone), buttons surface_2,
  controls surface_1→surface_2. Text rises one tier on hover.
- **Selected/active row**: ink wash one step stronger
  (`sidebar_row_active`: 4%+2%·s dark / 3% light). No accent fills.
- **Active workspace card**: hover wash (`sidebar_row_hover`), not accent.
- **Focus**: border-focus ring — accent (light) / brightened accent
  (dark), 2px. Inputs also deepen their border on focus.
- **Primary buttons** are monochrome ink fills with surface text
  (`solid_button_background/hover/text`), not accent fills; secondary
  buttons are ink washes (`button_secondary_background(hovered)`)
  with no border; destructive is a solid role fill with white text.
  Focus rings use `focus_ring()` (accent light / brightened accent dark).
- **Disabled**: one canonical whole-control dimming of **0.64**
  (fill, ink, and border alphas all scaled), applied in the shared
  button primitive; ad-hoc sites should follow the same value.
- **Pressed**: one step stronger than hover (surface_3 family).

## 5. Gradients

No gradient token system by design. Gradients are either:

- **Theme-derived**: the empty-state aurora (accent-tinted dot field +
  haze, from `accent`), skeleton shimmer (muted base + white sweep,
  §9), slider track fill (hard-stop accent/destructive→surface_3).
- **Hardcoded brand/artwork**: announcement/device mockups, the beta
  blue pill, ultrathink spectrum — fixed hex by intent; these identify
  external brands, they are not chrome.
- **Masks** (scroll fades, truncate fades): black/transparent only,
  colour-independent.

Rule: chrome gradients must derive from accent/foreground roles;
hardcoded hex is allowed only for brand artwork and media overlays.

## 6. Opacity

Alpha is used only as *ink/accent mixes over a surface* (the token
recipes in §1: washes 2–16%, text tiers 42–100%, borders 6–22%) or as
the window-material glass alpha (§7). Scrims are black at fixed
alphas (modal 60%). Nothing else should invent new alpha values —
pick the nearest token recipe.

## 7. Translucent vs solid

Per-variant setting (Settings → Appearance → Window), stored beside
the theme (`UiSettings.translucency_light/dark`):

- **Solid**: every surface paints its opaque tone (`background.a = 255`);
  background-image themes keep their image show-through (the image is
  the theme's, not desktop glass).
- **Translucent, whole-window**: one glass coat — the primary surface
  at the opacity setting — carries the window body; sidebar/content/
  settings go clear over it; raised chrome (popovers, menus) thins to
  the raised-glass fill (`floor + opacity × ratio`: dark 10 + 0.5·op,
  light 4 + 0.3·op); the rail shell is clear (0%) over the coat.
- **Translucent, sidebar-only**: glass (primary at opacity) only on
  sidebar + rail shell; content, header centre, and panes stay opaque.
- The rail's right edge is one straight hairline from the header curve
  down to the tray, where it fillets (radius = the header chrome
  corner, 10px) into the tray's top border; the sidebar's right border
  stops at the tray top. Below the curve is the always-visible tray
  (updates, load, disk, stay-awake, language servers, ports).
- Platform note: there is no desktop-blur backing in the native shell,
  so translucent glass reveals the theme's background image and body
  coat rather than the desktop. No blur-radius control exists.

## 8. App icon trail (rail)

- Shell: `app_rail_background()` — content tone (matches header and
  tray); clear in whole-window glass, tinted in sidebar-only.
- Glyphs: tertiary ink at rest, primary ink on hover/active; active
  tile = selected-row wash. Badges use accent/status roles.
- Usage rings: track = rail ring track tone; value strokes by level
  (healthy/fair/low/critical theme status colours).

## 9. Skeleton and loading

- Skeleton blocks: `muted_background()` base with a white sweep
  (`skeleton_colors()`: light highlight = white 64% over base, dark =
  4%) — accent-independent, follows surface/ink/contrast only.
- Shimmering text (working labels): base ink at 50% sweeping to full
  ink — derived from the caller's text colour, light/dark agnostic.
- Spinners take the caller's text colour (usually secondary/tertiary).

## 10. Appearance flow

Settings → Appearance (theme gallery, OS sync, window material) →
`UiSettings` (persisted `ui_settings.json`: theme id, per-variant
sync ids, per-variant window material) → every theme resolution goes
through `UiSettings::themed()` / the settings view's cached copy →
`Theme` roles above → components consume roles only.

Known bypasses (documented, deliberate): brand/agent mark colours,
file-type icon palettes, QR/fake-browser mock chrome, syntax colours
inside code/terminal ANSI (theme-derived), and the aurora's accent
curtains (accent-derived). New hardcoded hex in chrome code is a
review blocker — add a role instead.
