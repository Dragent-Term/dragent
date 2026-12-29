/**
 * Phone-side §9 failure screens (docs/design/e2ee.md §9), pure mapping.
 *
 * No React, no native imports: `securityStateFor` turns transport state into
 * a screen descriptor, so node tests can assert every §9 phone state and its
 * exact wording without loading the socket lifecycle. Rendering lives in
 * `SecurityScreen.tsx`.
 *
 * Wording is the design's, verbatim except for the `<desktop>` slot, which
 * takes the desktop's display name.
 */

export type SecurityScreenKind =
  /** §9: the desktop key differs from the phone's pin. Pair again / Remove. */
  | "key-changed"
  /** §9: the phone app predates the cut-over (relay-error updateRequired). */
  | "update-app"
  /** §9: the desktop predates E2EE. Set when the server says so (E2a flag). */
  | "update-desktop"
  /** §9: the phone is unknown/revoked, or paired before the cut-over. */
  | "pair-again"
  /** §6.3/§9: a same-account desktop the phone has no pin for. No name. */
  | "pair-desktop"
  /** §9: the handshake keeps failing. Backoff, never a downgrade. */
  | "cannot-connect"
  /** §9: the pin store failed its check. Fail closed, pair again. */
  | "store-lost"
  /** §9: frames went missing; the channel closed and reconnects. Transient. */
  | "interrupted";

export type SecurityScreenAction = "pair-again" | "remove-desktop" | "retry";

export interface SecurityScreenState {
  readonly kind: SecurityScreenKind;
  readonly title: string;
  readonly body: string;
  readonly actions: readonly SecurityScreenAction[];
  /** Transient notices auto-retry; they render inline, not as a screen. */
  readonly transient: boolean;
}

export interface SecurityLinkStatus {
  readonly state: "connecting" | "open" | "retrying" | "unpaired" | "lost" | "unavailable" | "closed";
  readonly problem: "interrupted" | "handshake" | "refused" | null;
}

export interface SecurityInputs {
  /** The E2EE link status for the targeted desktop, if any. */
  readonly secure?: SecurityLinkStatus | null | undefined;
  /** The relay socket error, if any (carries the §10 refusal wording). */
  readonly socketError?: string | null | undefined;
  /** True when this desktop previously held an open channel (§9 key change). */
  readonly wasOpen?: boolean | undefined;
  /** True when the server reports this desktop predates E2EE (E2a flag). */
  readonly desktopLegacy?: boolean | undefined;
  /** Display name for the `<desktop>` slot. */
  readonly desktopName?: string | undefined;
}

/** §10 refusal wording, kept next to the transport constants they mirror. */
export const UPDATE_APP_MESSAGE = "Update the Dragent app on this phone.";
export const PAIR_AGAIN_MESSAGE =
  "Pair this phone again to keep using it. Phone access is now end-to-end encrypted.";

export const STORE_LOST_MESSAGE =
  "Dragent's security records on this device couldn't be verified, so paired devices were reset. Pair again.";

function screen(
  kind: SecurityScreenKind,
  title: string,
  body: string,
  actions: readonly SecurityScreenAction[],
  transient = false,
): SecurityScreenState {
  return Object.freeze({ kind, title, body, actions: Object.freeze(actions), transient });
}

export type SecurityTranslateFn = (
  id: string,
  fallback: string,
  values?: Record<string, string | number>,
) => string;

const englishT: SecurityTranslateFn = (id, fallback, values) => {
  void id;
  let out = fallback;
  for (const [key, value] of Object.entries(values ?? {})) out = out.replaceAll(`{${key}}`, String(value));
  return out;
};

/**
 * Which §9 phone screen (if any) the person should see. Order matters: the
 * pin-store check comes first (fail closed), then the admission refusals,
 * then the link state.
 *
 * `securityStateFor` stays English for tests/logic; the socket-error
 * comparisons against `UPDATE_APP_MESSAGE` / `PAIR_AGAIN_MESSAGE` are
 * protocol matching against the transport's English literals and must not
 * be localized. UI layers call `securityStateForLocalized` with an
 * `i18n._`-shaped `t` so titles/bodies resolve via `security.*` catalog IDs.
 */
export function securityStateFor(input: SecurityInputs): SecurityScreenState | null {
  return securityStateForLocalized(input, englishT);
}

export function securityStateForLocalized(
  input: SecurityInputs,
  t: SecurityTranslateFn,
): SecurityScreenState | null {
  const name = (input.desktopName ?? "").trim() || t("security.desktop.this", "this desktop");
  const secure = input.secure ?? null;

  if (secure?.state === "lost") {
    return screen(
      "store-lost",
      t("security.action.pair-again", "Pair again"),
      t("security.store-lost.body", STORE_LOST_MESSAGE),
      ["pair-again"],
    );
  }
  if (input.socketError === UPDATE_APP_MESSAGE) {
    return screen(
      "update-app",
      t("security.update-app.title", UPDATE_APP_MESSAGE),
      t("security.update-app.body", "Phone access is now end-to-end encrypted."),
      ["retry"],
    );
  }
  if (input.socketError === PAIR_AGAIN_MESSAGE) {
    return screen("pair-again", t("security.pair-again.title", PAIR_AGAIN_MESSAGE), "", ["pair-again"]);
  }
  if (secure?.state === "unpaired") {
    // §6.3: a same-account desktop that isn't paired shows with no name.
    return screen("pair-desktop", t("security.pair-desktop.title", "Pair this desktop to open it."), "", ["pair-again"]);
  }
  if (secure?.problem === "refused") {
    return screen(
      "pair-again",
      t("security.pair-again.refused-title", "This phone isn't paired with {name} any more.", { name }),
      t("security.pair-again.body", "Pair again."),
      ["pair-again"],
    );
  }
  if (input.desktopLegacy === true) {
    return screen("update-desktop", t("security.update-desktop.title", "Update Dragent on {name} to connect.", { name }), "", ["retry"]);
  }
  if (secure?.problem === "handshake") {
    if (input.wasOpen === true) {
      return screen(
        "key-changed",
        t("security.key-changed.title", "This desktop's security key changed."),
        t("security.key-changed.body", "If you reinstalled Dragent or reset its keys, pair again from Settings → Mobile on that desktop. If you didn't, don't continue."),
        ["pair-again", "remove-desktop"],
      );
    }
    return screen(
      "cannot-connect",
      t("security.cannot-connect.title", "Can't make a secure connection to {name}.", { name }),
      t("security.cannot-connect.body", "Retrying…"),
      ["retry"],
    );
  }
  if (secure?.problem === "interrupted") {
    return screen(
      "interrupted",
      t("security.interrupted.title", "Connection to {name} was interrupted.", { name }),
      t("security.interrupted.body", "Reconnecting…"),
      ["retry"],
      true,
    );
  }
  return null;
}

/** Every §9 phone screen kind, for the preview harness and wording tests. */
export const SECURITY_SCREEN_KINDS: readonly SecurityScreenKind[] = Object.freeze([
  "key-changed",
  "update-app",
  "update-desktop",
  "pair-again",
  "pair-desktop",
  "cannot-connect",
  "store-lost",
  "interrupted",
]);
