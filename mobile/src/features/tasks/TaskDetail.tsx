import { useState } from "react";
import { StyleSheet, View } from "react-native";
import { useLingui } from "@lingui/react";
import {
  AppText,
  Avatar,
  Button,
  Card,
  EmptyState,
  StatusBadge,
} from "../../components";
import { ScrollScreen } from "../../layout";
import { useTheme } from "../../theme";
import { spacing } from "../../theme/tokens";
import type { PreviewSnapshot } from "../../preview/types";
import { Feedback } from "../shared/Feedback";
import {
  TASK_STATUS,
  selectPreviewTask,
  taskProjectNameLocalized,
  taskReference,
  timeAgoLocalized,
} from "./taskSamples";

export { CREATE_WORKSPACE_PREVIEW_MESSAGE } from "./taskSamples";

/**
 * One sample task: status, description, discussion placeholder and a
 * preview-only Create-workspace action. The action is a no-op with honest
 * messaging, matching other preview actions: clearly labelled preview-only,
 * nothing leaves the device, nothing is created.
 */
export function TaskDetail({
  snapshot,
  desktopId,
  taskId,
}: {
  snapshot: PreviewSnapshot;
  desktopId: string;
  taskId: string;
}) {
  const { theme } = useTheme();
  const { i18n } = useLingui();
  const t = (id: string, message: string, values?: Record<string, string | number>): string =>
    values === undefined ? i18n._({ id, message }) : i18n._({ id, message, values });
  const [feedback, setFeedback] = useState<string | null>(null);

  const task = selectPreviewTask(snapshot, desktopId, taskId);
  if (!task) {
    return (
      <ScrollScreen maxWidth={1040} contentStyle={styles.content}>
        <EmptyState
          title={i18n._({ id: "tasks.detail.unavailable-title", message: "Task unavailable" })}
          message={i18n._({
            id: "tasks.detail.unavailable-message",
            message: "This sample task is not part of that machine.",
          })}
        />
      </ScrollScreen>
    );
  }

  const status = TASK_STATUS[task.status];
  const statusLabel =
    task.status === "open"
      ? i18n._({ id: "tasks.status.open", message: "Open" })
      : i18n._({ id: "tasks.status.closed", message: "Closed" });
  const project = taskProjectNameLocalized(snapshot, task.projectId, t);

  return (
    <ScrollScreen maxWidth={1040} contentStyle={styles.content}>
      <AppText variant="caption" tone="textSubtle">
        {i18n._({
          id: "tasks.detail.preview-eyebrow",
          message: "Sample task · changes stay in this preview.",
        })}
      </AppText>
      <View style={styles.header}>
        <View style={styles.identityRow}>
          <StatusBadge label={statusLabel} tone={status.tone} />
          <AppText variant="caption" tone="textMuted" numberOfLines={1} style={styles.identity}>
            {i18n._({
              id: "tasks.project-ref",
              message: "{project} · {ref}",
              values: { project, ref: taskReference(task) },
            })}
          </AppText>
        </View>
        <AppText variant="title" accessibilityRole="header" style={styles.title}>
          {task.title}
        </AppText>
        <View style={styles.byline}>
          <Avatar name={task.author} size={16} />
          <AppText variant="caption" tone="textMuted" numberOfLines={1} style={styles.bylineText}>
            {i18n._({
              id: "tasks.detail.byline",
              message: "{author} · {updated}",
              values: {
                author: task.author,
                updated: timeAgoLocalized(task.updatedAt, Date.now(), t),
              },
            })}
          </AppText>
        </View>
      </View>
      <Card
        title={i18n._({ id: "tasks.detail.status-title", message: "Status" })}
        subtitle={i18n._({
          id: "tasks.detail.status-subtitle",
          message: "Sample state only — nothing syncs.",
        })}
      >
        <View style={styles.statusRow}>
          <StatusBadge label={statusLabel} tone={status.tone} />
          <AppText variant="caption" tone="textMuted" style={styles.statusCopy}>
            {task.status === "open"
              ? i18n._({
                  id: "tasks.detail.status-open",
                  message: "Open in this preview. Closing is disabled here.",
                })
              : i18n._({
                  id: "tasks.detail.status-closed",
                  message: "Closed in this sample set. Reopening is disabled here.",
                })}
          </AppText>
        </View>
      </Card>
      <Card title={i18n._({ id: "tasks.detail.description-title", message: "Description" })}>
        <AppText selectable>{task.description}</AppText>
      </Card>
      <Card
        title={i18n._({ id: "tasks.detail.discussion-title", message: "Discussion" })}
        subtitle={i18n._({
          id: "tasks.detail.discussion-subtitle",
          message: "Read-only placeholder — sample tasks carry no comments.",
        })}
      >
        <EmptyState
          title={i18n._({ id: "tasks.detail.no-discussion-title", message: "No discussion yet" })}
          message={i18n._({
            id: "tasks.detail.no-discussion-message",
            message: "Comments on sample tasks are not part of this preview. Nothing is posted anywhere.",
          })}
        />
      </Card>
      <Card
        title={i18n._({ id: "tasks.detail.workspace-title", message: "Workspace" })}
        subtitle={i18n._({
          id: "tasks.detail.workspace-subtitle",
          message: "Preview-only — no workspace is created.",
        })}
      >
        <AppText variant="caption" tone="textMuted">
          {i18n._({
            id: "tasks.detail.workspace-help",
            message:
              "Starting real work from a task needs a workspace. Creation stays disabled in this local preview.",
          })}
        </AppText>
        <View style={styles.actions}>
          <Button
            label={i18n._({
              id: "tasks.detail.create-workspace",
              message: "Create workspace (preview)",
            })}
            size="sm"
            variant="ghost"
            onPress={() =>
              setFeedback(
                i18n._({
                  id: "tasks.detail.create-workspace-preview",
                  message:
                    "Workspace creation is disabled in this local preview. Nothing was created — no branch or workspace was added.",
                }),
              )
            }
          />
        </View>
        <Feedback message={feedback} />
      </Card>
      <View
        accessible
        accessibilityLabel={i18n._({
          id: "tasks.detail.local-notice",
          message: "Local preview notice",
        })}
        style={[styles.notice, { borderColor: theme.colors.border, backgroundColor: theme.colors.surfaceRaised }]}
      >
        <AppText variant="caption" tone="textMuted" style={styles.noticeText}>
          {i18n._({
            id: "tasks.detail.local-notice-message",
            message: "Local preview using sample data. No provider was contacted.",
          })}
        </AppText>
      </View>
    </ScrollScreen>
  );
}

const styles = StyleSheet.create({
  content: { gap: spacing.md },
  header: { gap: spacing.sm, minWidth: 0 },
  identityRow: { flexDirection: "row", alignItems: "center", gap: spacing.sm, minWidth: 0 },
  identity: { flex: 1, minWidth: 0 },
  title: { fontWeight: "700" },
  byline: { flexDirection: "row", alignItems: "center", gap: 6, flexShrink: 1, minWidth: 0 },
  bylineText: { flexShrink: 1, minWidth: 0 },
  statusRow: { flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: spacing.sm },
  statusCopy: { flexGrow: 1, flexShrink: 1, flexBasis: 160, minWidth: 0 },
  actions: { flexDirection: "row", flexWrap: "wrap", gap: spacing.sm },
  notice: {
    flexDirection: "row",
    alignItems: "center",
    gap: spacing.sm,
    borderWidth: 1,
    borderRadius: 10,
    borderCurve: "continuous",
    paddingVertical: spacing.sm,
    paddingHorizontal: spacing.md,
    minWidth: 0,
  },
  noticeText: { flex: 1, minWidth: 0 },
});
