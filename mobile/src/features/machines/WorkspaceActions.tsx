import { useCallback, useState, type ReactNode } from "react";
import { Alert, StyleSheet, View } from "react-native";
import { useLingui } from "@lingui/react";
import { AgentStateDot } from "../../components";
import { ActionSheet, type SheetAction } from "../../components/ActionSheet";
import { confirmAction } from "../../components/confirmAction";
import { statusDot } from "../../machines/attention";
import { needsSummaryLocalized } from "./MachineRows";
import { useMachine } from "../../machines/MachineContext";
import { setPinned } from "../../machines/pins";
import type { DirectoryWorkspace } from "../../machines/workspaceDirectory";
import { deleteWorkspace, type WorkspaceDeleteResult } from "../../transport/relayRpcMethods";
import { blockedMessage } from "../../machines/workspaceDelete";

/** How long the action sheet takes to fade out. */
const SHEET_CLOSE_MS = 350;

/** The desktop's own id for a workspace: only those can be deleted from here. */
function deletableId(workspace: DirectoryWorkspace): string | null {
  return /^[A-Za-z0-9]{1,64}$/.test(workspace.key) ? workspace.key : null;
}

/**
 * A workspace's long-press actions: pin or unpin it (on this phone), and
 * delete it on the desktop. Deleting asks first; if agents still work there
 * or a worktree has uncommitted changes, the desktop says so and the person
 * chooses whether to delete anyway. The row hides at once and comes back if
 * the desktop doesn't delete it.
 */
export function useWorkspaceActions(deviceId: string, pinned: readonly string[]): {
  open: (workspace: DirectoryWorkspace) => void;
  /** Rows to leave out while their delete is under way. */
  hidden: ReadonlySet<string>;
  sheet: ReactNode;
} {
  const { rpc } = useMachine();
  const { i18n } = useLingui();
  const t = (id: string, message: string, values?: Record<string, string | number>): string =>
    values === undefined ? i18n._({ id, message }) : i18n._({ id, message, values });
  const [target, setTarget] = useState<DirectoryWorkspace | null>(null);
  const [hidden, setHidden] = useState<ReadonlySet<string>>(new Set());

  const hide = useCallback((key: string, on: boolean) => {
    setHidden((prev) => {
      const next = new Set(prev);
      if (on) next.add(key);
      else next.delete(key);
      return next;
    });
  }, []);

  const runDelete = useCallback(
    async (workspace: DirectoryWorkspace, id: string, force: boolean) => {
      if (!rpc) {
        Alert.alert(t("machines.actions.delete-failed-title", "Couldn't delete the workspace"), t("machines.actions.not-connected", "This desktop isn't connected right now."));
        return;
      }
      hide(workspace.key, true);
      let result: WorkspaceDeleteResult;
      try {
        result = await deleteWorkspace(rpc, id, force);
      } catch (error) {
        hide(workspace.key, false);
        const reason = error instanceof Error && error.message ? error.message : t("machines.actions.no-answer", "The desktop didn't answer.");
        Alert.alert(t("machines.actions.delete-failed-title", "Couldn't delete the workspace"), reason);
        return;
      }
      if (result.deleted) {
        // The catalog drops it; the pin goes too.
        void setPinned(deviceId, workspace.key, false);
        return;
      }
      hide(workspace.key, false);
      confirmAction({
        title: t("machines.actions.delete-anyway-title", "Delete {name} anyway?", { name: workspace.name }),
        message: blockedMessage(result),
        actionLabel: t("machines.actions.delete-anyway", "Delete anyway"),
        actionStyle: "destructive",
        onConfirm: () => void runDelete(workspace, id, true),
      });
    },
    [rpc, deviceId, hide, t],
  );

  const askDelete = useCallback(
    (workspace: DirectoryWorkspace) => {
      const id = deletableId(workspace);
      if (!id) return;
      confirmAction({
        title: t("machines.actions.delete-title", "Delete {name}?", { name: workspace.name }),
        message: workspace.mainCheckout
          ? t("machines.actions.delete-main-checkout", "It's the project's own checkout, so it only closes in Dragent. Its files stay on the desktop.")
          : t("machines.actions.delete-worktree", "Its tabs close and its worktree folder ({branch}) is removed from the desktop.", { branch: workspace.branch }),
        actionLabel: t("machines.common.delete", "Delete"),
        actionStyle: "destructive",
        onConfirm: () => void runDelete(workspace, id, false),
      });
    },
    [runDelete, t],
  );

  const isPinned = target ? pinned.includes(target.key) : false;
  const actions: SheetAction[] = target
    ? [
        {
          label: isPinned ? t("machines.actions.unpin", "Unpin") : t("machines.actions.pin-to-top", "Pin to top"),
          detail: isPinned ? undefined : t("machines.actions.pin-detail", "Keep it above the other workspaces on this phone"),
          icon: isPinned ? "pin-off" : "pin",
          onPress: () => void setPinned(deviceId, target.key, !isPinned),
        },
        ...(deletableId(target)
          ? [{
              label: t("machines.actions.delete-workspace", "Delete workspace"),
              detail: target.mainCheckout ? t("machines.actions.delete-detail-stay", "Closes it in Dragent; files stay") : t("machines.actions.delete-detail-remove", "Removes its worktree on the desktop"),
              icon: "trash" as const,
              destructive: true,
              // After the sheet has gone: iOS won't show an alert over a closing modal.
              onPress: () => setTimeout(() => askDelete(target), SHEET_CLOSE_MS),
            }]
          : []),
      ]
    : [];
  const dot = target ? statusDot(target.needs) : null;
  const sheet = (
    <ActionSheet
      visible={target !== null}
      title={target?.name ?? ""}
      subtitle={target ? [target.projectName, target.branch, needsSummaryLocalized(t, target.needs)].filter(Boolean).join(" · ") : undefined}
      header={dot ? <View style={styles.dot}><AgentStateDot state={dot} /></View> : undefined}
      actions={actions}
      onClose={() => setTarget(null)}
    />
  );
  return { open: setTarget, hidden, sheet };
}

const styles = StyleSheet.create({
  dot: { width: 14, alignItems: "center" },
});
