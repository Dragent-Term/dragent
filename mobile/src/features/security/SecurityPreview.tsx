import { useLingui } from "@lingui/react";
import { useCallback } from "react";
import { StyleSheet, View } from "react-native";
import { AppText } from "../../components";
import { SecurityScreen } from "./SecurityScreen";
import { SECURITY_SCREEN_KINDS, UPDATE_APP_MESSAGE, securityStateForLocalized, type SecurityScreenKind } from "./securityStates";

const SAMPLE_DESKTOP = "Studio";

const PREVIEW_KIND_LABELS: Record<SecurityScreenKind, { id: string; message: string }> = {
  "key-changed": { id: "security.preview.kind.key-changed", message: "Key changed" },
  "update-app": { id: "security.preview.kind.update-app", message: "Update app" },
  "update-desktop": { id: "security.preview.kind.update-desktop", message: "Update desktop" },
  "pair-again": { id: "security.preview.kind.pair-again", message: "Pair again" },
  "pair-desktop": { id: "security.preview.kind.pair-desktop", message: "Pair desktop" },
  "cannot-connect": { id: "security.preview.kind.cannot-connect", message: "Cannot connect" },
  "store-lost": { id: "security.preview.kind.store-lost", message: "Store lost" },
  interrupted: { id: "security.preview.kind.interrupted", message: "Interrupted" },
};

function sampleInput(kind: SecurityScreenKind): Parameters<typeof securityStateForLocalized>[0] {
  switch (kind) {
    case "store-lost":
      return { secure: { state: "lost", problem: null } };
    case "update-app":
      return { socketError: UPDATE_APP_MESSAGE };
    case "update-desktop":
      return { desktopLegacy: true, desktopName: SAMPLE_DESKTOP };
    case "pair-again":
      return { secure: { state: "retrying", problem: "refused" }, desktopName: SAMPLE_DESKTOP };
    case "pair-desktop":
      return { secure: { state: "unpaired", problem: null } };
    case "cannot-connect":
      return { secure: { state: "retrying", problem: "handshake" }, desktopName: SAMPLE_DESKTOP };
    case "key-changed":
      return {
        secure: { state: "retrying", problem: "handshake" },
        wasOpen: true,
        desktopName: SAMPLE_DESKTOP,
      };
    case "interrupted":
      return { secure: { state: "retrying", problem: "interrupted" }, desktopName: SAMPLE_DESKTOP };
  }
}

/**
 * Every phone-side §9 screen (docs/design/e2ee.md §9) with the transport
 * state that triggers it. Mounted by the preview harness (one line);
 * each entry also names its trigger for reviewers without a running relay.
 */
export function SecurityPreview({ onAction }: { onAction: (kind: SecurityScreenKind) => void }) {
  const { i18n } = useLingui();
  const t = useCallback(
    (id: string, fallback: string, values?: Record<string, string | number>) => i18n._({ id, message: fallback, ...(values ? { values } : {}) }),
    [i18n],
  );
  return (
    <View style={styles.list}>
      {SECURITY_SCREEN_KINDS.map((kind) => {
        const state = securityStateForLocalized(sampleInput(kind), t);
        if (!state) return null;
        return (
          <View key={kind} style={styles.entry}>
            <AppText variant="caption" tone="textMuted">
              {i18n._(PREVIEW_KIND_LABELS[kind])}
            </AppText>
            <SecurityScreen
              state={state}
              desktopName={SAMPLE_DESKTOP}
              onPairAgain={() => onAction(kind)}
              onRemoveDesktop={() => onAction(kind)}
              onRetry={() => onAction(kind)}
            />
          </View>
        );
      })}
    </View>
  );
}

const styles = StyleSheet.create({
  list: { gap: 24 },
  entry: { gap: 4 },
});
