import { StyleSheet, View } from "react-native";
import { useLingui } from "@lingui/react";
import { AppText, Button } from "../../components";
import { useTheme } from "../../theme";
import { spacing } from "../../theme/tokens";
import { TASK_STATUSES, type TaskListFilter, type TaskPriority, type TaskStatus } from "../../tasks/types";

/** The statuses a filter shows, in board order. */
export function taskStatusLabel(
  t: (id: string, message: string, values?: Record<string, string | number>) => string,
  key: TaskStatus,
): string {
  switch (key) {
    case "backlog": return t("machines.tasks.status.backlog", "Backlog");
    case "todo": return t("machines.tasks.status.todo", "Todo");
    case "in_progress": return t("machines.tasks.status.in-progress", "In progress");
    case "in_review": return t("machines.tasks.status.in-review", "In review");
    case "done": return t("machines.tasks.status.done", "Done");
    case "canceled": return t("machines.tasks.status.canceled", "Canceled");
  }
}

export function taskPriorityLabel(
  t: (id: string, message: string, values?: Record<string, string | number>) => string,
  key: TaskPriority,
): string {
  switch (key) {
    case "urgent": return t("machines.tasks.priority.urgent", "Urgent");
    case "high": return t("machines.tasks.priority.high", "High");
    case "medium": return t("machines.tasks.priority.medium", "Medium");
    case "low": return t("machines.tasks.priority.low", "Low");
    case "none": return t("machines.tasks.priority.none", "No priority");
  }
}

export function statusesFor(filter: TaskListFilter): readonly TaskStatus[] {
  return TASK_STATUSES.filter((key) =>
    filter === "all" ? true : filter === "closed" ? key === "done" || key === "canceled" : key !== "done" && key !== "canceled",
  );
}

/** "Move DRA-3 to": a chip per status, the way a card is dropped on a column. */
export function MoveBar({
  label,
  current,
  statuses,
  busy,
  onMove,
  onCancel,
}: {
  label: string;
  current: TaskStatus;
  statuses: readonly TaskStatus[];
  busy: boolean;
  onMove: (status: TaskStatus) => void;
  onCancel: () => void;
}) {
  const { theme } = useTheme();
  const { i18n } = useLingui();
  const t = (id: string, message: string, values?: Record<string, string | number>): string =>
    values === undefined ? i18n._({ id, message }) : i18n._({ id, message, values });
  return (
    <View style={[styles.moveBar, { borderColor: theme.colors.accent, backgroundColor: theme.colors.surface }]}>
      <AppText style={styles.name} numberOfLines={1}>{label}</AppText>
      <View style={styles.chips}>
        {statuses.map((key) => (
          <Button
            key={key}
            label={taskStatusLabel(t, key)}
            size="sm"
            variant={key === current ? "primary" : "ghost"}
            disabled={busy || key === current}
            onPress={() => onMove(key)}
          />
        ))}
        <Button label={t("machines.common.cancel", "Cancel")} size="sm" variant="ghost" onPress={onCancel} />
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  name: { fontWeight: "600" },
  chips: { flexDirection: "row", flexWrap: "wrap", gap: spacing.xs },
  moveBar: { gap: spacing.xs, padding: spacing.sm, borderRadius: 10, borderWidth: 1 },
});
