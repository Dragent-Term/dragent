import { useEffect, useMemo, useState } from "react";
import { useLingui } from "@lingui/react";
import { useI18nLocale } from "../../i18n";
import { FlatList, ScrollView, StyleSheet, View } from "react-native";
import { router } from "expo-router";
import {
  AppText,
  Avatar,
  Button,
  Control,
  EmptyState,
  Icon,
  LoadingState,
  SearchField,
  SelectPopover,
  StatusBadge,
  TabStrip,
  OptionRow,
} from "../../components";
import { useTheme } from "../../theme";
import { spacing } from "../../theme/tokens";
import { Feedback } from "../shared/Feedback";
import { useMachine } from "../../machines/MachineContext";
import { machineNewTaskPath, machineTaskPath } from "../../machines/routes";
import { useLiveTaskList } from "../../tasks/useLiveTasks";
import { listTrackers, startTasks, taskOptions, updateTask } from "../../tasks/rpc";
import {
  TASK_STATUSES,
  TASK_STATUS_META,
  dueLabelLocalized,
  shortAgeLocalized,
  type LiveTask,
  type TaskListFilter,
  type TaskStatus,
  type Tracker,
} from "../../tasks/types";
import { AgentChips, useStartOptions } from "./StartPickers";
import { MachineTrackerView } from "./MachineTrackerView";
import { MoveBar, statusesFor, taskPriorityLabel, taskStatusLabel } from "./TaskMove";

const STATUS_IDS = ["open", "closed", "all"] as const;
const LAYOUT_IDS = ["list", "board"] as const;

const EVERYONE = "__everyone__";
const ANY_LABEL = "__any__";
const DRAGENT = "__dragent__";

/** One task: title, then key, project, priority and comments, then who and when. */
function TaskRow({
  task,
  selecting,
  selected,
  onOpen,
  onToggle,
}: {
  task: LiveTask;
  selecting: boolean;
  selected: boolean;
  onOpen: () => void;
  onToggle: () => void;
}) {
  const { theme } = useTheme();
  const { i18n } = useLingui();
  const t = (id: string, message: string, values?: Record<string, string | number>): string =>
    values === undefined ? i18n._({ id, message }) : i18n._({ id, message, values });
  const locale = useI18nLocale();
  const statusLabel = taskStatusLabel(t, task.status);
  const bits = [
    task.project,
    task.priority !== "none" ? taskPriorityLabel(t, task.priority) : null,
    task.dueAt ? dueLabelLocalized(task.dueAt, Date.now(), locale, t) : null,
    task.commentCount > 0 ? t("machines.tasks.comment-count", "{count, plural, one {# comment} other {# comments}}", { count: task.commentCount }) : null,
  ].filter(Boolean);
  return (
    <Control
      accessibilityRole={selecting ? "checkbox" : "button"}
      {...(selecting ? { accessibilityState: { checked: selected } } : {})}
      accessibilityLabel={t("machines.tasks.row-accessibility", "{key}, {title}, {status}{assignee}", { key: task.key, title: task.title, status: statusLabel, assignee: task.assignee ? t("machines.tasks.assigned-to", ", assigned to {name}", { name: task.assignee.name }) : "" })}
      accessibilityHint={selecting ? undefined : t("machines.tasks.select-several-hint", "Long press to select several")}
      onPress={selecting ? onToggle : onOpen}
      onLongPress={onToggle}
      style={({ pressed, hovered }) => [
        styles.row,
        {
          borderColor: theme.colors.border,
          backgroundColor: selected ? theme.colors.surfaceRaised : pressed || hovered ? theme.colors.surface : undefined,
        },
      ]}
    >
      {selecting ? (
        <View style={[styles.check, { borderColor: selected ? theme.colors.accent : theme.colors.border, backgroundColor: selected ? theme.colors.accent : undefined }]}>
          {selected ? <Icon name="check" size={12} tone="onAccent" /> : null}
        </View>
      ) : (
        <Icon name="tasks" size={16} tone={task.status === "done" || task.status === "canceled" ? "textMuted" : "accent"} />
      )}
      <View style={styles.copy}>
        <AppText style={styles.name} numberOfLines={2}>{task.title}</AppText>
        <AppText variant="caption" tone="textMuted" numberOfLines={1}>{[task.key, ...bits].join(" · ")}</AppText>
        <View style={styles.metaRow}>
          {task.assignee ? (
            <>
              <Avatar name={task.assignee.name} size={16} />
              <AppText variant="caption" tone="textMuted" numberOfLines={1} style={styles.metaName}>{task.assignee.name}</AppText>
            </>
          ) : (
            <AppText variant="caption" tone="textSubtle">{t("machines.tasks.unassigned", "Unassigned")}</AppText>
          )}
          <AppText variant="caption" tone="textSubtle">{shortAgeLocalized(task.updatedAt, Date.now(), t)}</AppText>
        </View>
      </View>
      {selecting ? null : <Icon name="chevron-right" size={16} />}
    </Control>
  );
}

/** A board column's card. A long press picks it up to move. */
function BoardCard({ task, moving, onOpen, onMove }: { task: LiveTask; moving: boolean; onOpen: () => void; onMove: () => void }) {
  const { theme } = useTheme();
  const { i18n } = useLingui();
  const t = (id: string, message: string, values?: Record<string, string | number>): string =>
    values === undefined ? i18n._({ id, message }) : i18n._({ id, message, values });
  return (
    <Control
      accessibilityRole="button"
      accessibilityLabel={t("machines.tasks.card-accessibility", "{key}, {title}{assignee}", { key: task.key, title: task.title, assignee: task.assignee ? t("machines.tasks.assigned-to", ", assigned to {name}", { name: task.assignee.name }) : "" })}
      accessibilityHint={t("machines.tasks.move-hint", "Long press to move it to another status")}
      onPress={onOpen}
      onLongPress={onMove}
      style={({ pressed, hovered }) => [
        styles.card,
        {
          borderColor: moving ? theme.colors.accent : theme.colors.border,
          backgroundColor: pressed || hovered ? theme.colors.surfaceRaised : theme.colors.surface,
        },
      ]}
    >
      <AppText numberOfLines={3} style={styles.name}>{task.title}</AppText>
      <View style={styles.metaRow}>
        <AppText variant="caption" tone="textMuted">{task.key}</AppText>
        {task.priority !== "none" ? <AppText variant="caption" tone="textMuted">{taskPriorityLabel(t, task.priority)}</AppText> : null}
        <View style={styles.spacer} />
        {task.assignee ? <Avatar name={task.assignee.name} size={16} /> : null}
      </View>
    </Control>
  );
}

function TaskBoard({
  tasks,
  filter,
  moving,
  onOpen,
  onMove,
}: {
  tasks: readonly LiveTask[];
  filter: TaskListFilter;
  moving: string | null;
  onOpen: (task: LiveTask) => void;
  onMove: (task: LiveTask) => void;
}) {
  const { theme } = useTheme();
  const { i18n } = useLingui();
  const t = (id: string, message: string, values?: Record<string, string | number>): string =>
    values === undefined ? i18n._({ id, message }) : i18n._({ id, message, values });
  return (
    <ScrollView horizontal style={styles.frame} contentContainerStyle={styles.board} showsHorizontalScrollIndicator>
      {statusesFor(filter).map((key) => {
        const inColumn = tasks.filter((task) => task.status === key);
        const meta = TASK_STATUS_META[key];
        return (
          <View key={key} style={[styles.column, { backgroundColor: theme.colors.background, borderColor: theme.colors.border }]}>
            <View style={styles.columnHeader}>
              <StatusBadge label={taskStatusLabel(t, key)} tone={meta.tone} />
              <AppText variant="caption" tone="textMuted">{String(inColumn.length)}</AppText>
            </View>
            <ScrollView contentContainerStyle={styles.columnBody}>
              {inColumn.length === 0 ? (
                <AppText variant="caption" tone="textSubtle">{t("machines.tasks.nothing-here", "Nothing here")}</AppText>
              ) : (
                inColumn.map((task) => (
                  <BoardCard key={task.id} task={task} moving={moving === task.id} onOpen={() => onOpen(task)} onMove={() => onMove(task)} />
                ))
              )}
            </ScrollView>
          </View>
        );
      })}
    </ScrollView>
  );
}

type Row = { kind: "header"; status: TaskStatus; count: number } | { kind: "task"; task: LiveTask };

/**
 * Live Tasks for the machine hub, with what the desktop's Tasks page does:
 * the organisation's tasks (filter by status, assignee and label; a list
 * grouped by status, or a board), several at once (move or start them),
 * and the items of each connected tracker.
 */
export function MachineTasksSection({ deviceId }: { deviceId: string }) {
  const { theme } = useTheme();
  const { i18n } = useLingui();
  const t = (id: string, message: string, values?: Record<string, string | number>): string =>
    values === undefined ? i18n._({ id, message }) : i18n._({ id, message, values });
  const machine = useMachine();
  const rpc = machine.rpc;
  const { options } = useStartOptions(rpc, taskOptions);
  const [trackers, setTrackers] = useState<readonly Tracker[]>([]);
  const [source, setSource] = useState(DRAGENT);
  const [status, setStatus] = useState<TaskListFilter>("open");
  const [assignee, setAssignee] = useState(EVERYONE);
  const [label, setLabel] = useState(ANY_LABEL);
  const [layout, setLayout] = useState<"list" | "board">("list");
  const [menu, setMenu] = useState<"source" | "assignee" | "label" | "bulk-status" | "bulk-project" | null>(null);
  const [draft, setDraft] = useState("");
  const [query, setQuery] = useState("");
  const [collapsed, setCollapsed] = useState<ReadonlySet<TaskStatus>>(new Set());
  const [selecting, setSelecting] = useState(false);
  const [selected, setSelected] = useState<ReadonlySet<string>>(new Set());
  const [moving, setMoving] = useState<LiveTask | null>(null);
  const [startSheet, setStartSheet] = useState(false);
  const [startAgent, setStartAgent] = useState<string | null>(null);
  const [startProject, setStartProject] = useState<string>("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);

  useEffect(() => {
    if (rpc === null) return;
    let cancelled = false;
    listTrackers(rpc).then((list) => !cancelled && setTrackers(list), () => undefined);
    return () => {
      cancelled = true;
    };
  }, [rpc]);
  // Search after a pause in typing, not on every keystroke.
  useEffect(() => {
    const timer = setTimeout(() => setQuery(draft.trim()), 400);
    return () => clearTimeout(timer);
  }, [draft]);
  const live = useLiveTaskList({
    status,
    q: query,
    assignee: assignee === EVERYONE ? "" : assignee,
    label: label === ANY_LABEL ? "" : label,
  });
  const tasks = useMemo(() => (live.state.status === "live" ? live.state.result.tasks : []), [live.state]);

  const rows = useMemo<Row[]>(() => {
    const out: Row[] = [];
    for (const key of statusesFor(status)) {
      const inGroup = tasks.filter((task) => task.status === key);
      if (inGroup.length === 0) continue;
      out.push({ kind: "header", status: key, count: inGroup.length });
      if (!collapsed.has(key)) for (const task of inGroup) out.push({ kind: "task", task });
    }
    return out;
  }, [tasks, status, collapsed]);

  const statusOptions = STATUS_IDS.map((id) => id === "open"
    ? { id, label: t("machines.tasks.filter.open", "Open"), hint: t("machines.tasks.filter.open-hint", "Backlog, todo, in progress and in review") }
    : id === "closed"
      ? { id, label: t("machines.tasks.filter.closed", "Closed"), hint: t("machines.tasks.filter.closed-hint", "Done and canceled") }
      : { id, label: t("machines.tasks.filter.all", "All"), hint: t("machines.tasks.filter.all-hint", "Every task") });
  const layoutOptions = LAYOUT_IDS.map((id) => id === "list"
    ? { id, label: t("machines.tasks.layout.list", "List"), hint: t("machines.tasks.layout.list-hint", "Tasks grouped by status") }
    : { id, label: t("machines.tasks.layout.board", "Board"), hint: t("machines.tasks.layout.board-hint", "A column for each status") });
  const sourceOptions = [
    { id: DRAGENT, label: t("machines.tasks.source.dragent", "Dragent tasks"), hint: t("machines.tasks.source.dragent-hint", "Your organisation's tasks") },
    ...trackers.map((tracker) => ({ id: tracker.key, label: tracker.label, hint: t("machines.tasks.source.items-in", "Items in {tracker}", { tracker: tracker.label }) })),
  ];
  const sourcePicker =
    trackers.length > 0 ? (
      <SelectPopover
        label={t("machines.tasks.show", "Show")}
        caption={t("machines.tasks.show-caption", "SHOW")}
        options={sourceOptions}
        value={source}
        onChange={(next) => {
          setSource(next);
          setSelecting(false);
          setSelected(new Set());
          setMoving(null);
        }}
        open={menu === "source"}
        onOpenChange={(open) => setMenu(open ? "source" : null)}
      />
    ) : null;

  const tracker = trackers.find((entry) => entry.key === source);
  if (tracker) {
    return (
      <View style={styles.frame}>
        <View style={styles.controls}>{sourcePicker}</View>
        <MachineTrackerView tracker={tracker} deviceId={deviceId} options={options} />
      </View>
    );
  }

  const toggle = (task: LiveTask) => {
    setSelecting(true);
    setSelected((current) => {
      const next = new Set(current);
      if (next.has(task.id)) next.delete(task.id);
      else next.add(task.id);
      return next;
    });
  };
  const chosen = tasks.filter((task) => selected.has(task.id));
  const endSelection = () => {
    setSelecting(false);
    setSelected(new Set());
    setStartSheet(false);
  };

  const moveTasks = async (list: readonly LiveTask[], to: TaskStatus) => {
    if (rpc === null) return;
    setMenu(null);
    setBusy(true);
    setError(null);
    let failed = 0;
    for (const task of list) {
      if (task.status === to) continue;
      try {
        await updateTask(rpc, task.key, { status: to });
      } catch {
        failed += 1;
      }
    }
    setBusy(false);
    setMoving(null);
    if (failed > 0) setError(t("machines.tasks.move-failed", "{failed} of {total} didn't move. Try again.", { failed, total: list.length }));
    live.retry();
  };

  const agents = options?.agents ?? [];
  const chosenAgent = startAgent ?? agents.find((agent) => agent.key !== "dragent")?.key ?? agents[0]?.key ?? null;
  const startChosen = async () => {
    if (rpc === null || !chosenAgent) return;
    setBusy(true);
    setError(null);
    setStartSheet(false);
    const keys = chosen.map((task) => task.key);
    const failures: string[] = [];
    let done = 0;
    setNote(t("machines.tasks.starting-tasks", "Starting {count, plural, one {# task} other {# tasks}} on the desktop, one after another…", { count: keys.length }));
    try {
      await startTasks(
        rpc,
        { tasks: keys, agent: chosenAgent, ...(startProject ? { project: startProject } : {}) },
        (key, result) => {
          done += 1;
          if (!result.started) failures.push(t("machines.tasks.start-failure", "{key}: {reason}", { key, reason: result.reason ?? t("machines.tasks.didnt-start", "didn't start") }));
          setNote(t("machines.tasks.started-progress", "Started {done} of {total}…", { done: done - failures.length, total: keys.length }));
        },
      );
      setNote(t("machines.tasks.started-done", "Started {done} of {total} on the desktop.", { done: keys.length - failures.length, total: keys.length }));
      if (failures.length > 0) setError(failures.join("\n"));
      endSelection();
    } catch {
      setError(t("machines.tasks.start-stopped", "The desktop stopped answering. Check it's online; tasks already started keep going."));
    } finally {
      setBusy(false);
    }
  };

  const members = options?.members ?? [];
  const assigneeOptions = [
    { id: EVERYONE, label: t("machines.tasks.assignee.everyone", "Everyone") },
    { id: "me", label: t("machines.tasks.assignee.me", "Assigned to me") },
    { id: "none", label: t("machines.tasks.unassigned", "Unassigned") },
    ...members.map((member) => ({ id: member.id, label: member.name })),
  ];
  const labelOptions = [{ id: ANY_LABEL, label: t("machines.tasks.any-label", "Any label") }, ...(options?.labels ?? []).map((name) => ({ id: name, label: name }))];

  const controls = (
    <View style={styles.controls}>
      <View style={styles.toolbar}>
        <SearchField
          label={t("machines.tasks.search-label", "Search tasks")}
          placeholder={t("machines.tasks.search-placeholder", "Search key, title or description…")}
          value={draft}
          onChangeText={setDraft}
          style={styles.search}
          autoCapitalize="none"
          autoCorrect={false}
        />
        <Button label={t("machines.new-task.title", "New task")} size="sm" onPress={() => router.push(machineNewTaskPath(deviceId))} />
      </View>
      <TabStrip label={t("machines.tasks.status-tab-label", "Task status")} options={statusOptions} value={status} onChange={setStatus} />
      <OptionRow accessibilityLabel={t("machines.tasks.filters-label", "Filters")}>
        {sourcePicker}
        <SelectPopover
          label={t("machines.task-detail.assignee", "Assignee")}
          caption={t("machines.tasks.assignee-caption", "ASSIGNEE")}
          options={assigneeOptions}
          value={assignee}
          onChange={setAssignee}
          open={menu === "assignee"}
          onOpenChange={(open) => setMenu(open ? "assignee" : null)}
          searchable={assigneeOptions.length > 8}
          searchPlaceholder={t("machines.task-detail.find-member", "Find a member")}
        />
        <SelectPopover
          label={t("machines.tasks.label", "Label")}
          caption={t("machines.tasks.label-caption", "LABEL")}
          options={labelOptions}
          value={label}
          onChange={setLabel}
          open={menu === "label"}
          onOpenChange={(open) => setMenu(open ? "label" : null)}
          searchable={labelOptions.length > 8}
          searchPlaceholder={t("machines.tasks.find-label", "Find a label")}
        />
        <Button
          label={selecting ? t("machines.common.done", "Done") : t("machines.tasks.select", "Select")}
          size="sm"
          variant="ghost"
          onPress={() => (selecting ? endSelection() : setSelecting(true))}
        />
      </OptionRow>
      <TabStrip
        label={t("machines.tasks.layout-label", "Layout")}
        options={layoutOptions}
        value={layout}
        onChange={(next) => {
          setLayout(next);
          setMoving(null);
        }}
      />
      {selecting ? (
        <View style={[styles.selectionBar, { borderColor: theme.colors.border, backgroundColor: theme.colors.surface }]}>
          <AppText style={styles.name}>{t("machines.tasks.selected-count", "{count} selected", { count: chosen.length })}</AppText>
          <View style={styles.spacer} />
          <SelectPopover
            label={t("machines.tasks.move-to", "Move to")}
            caption={t("machines.tasks.move-to-caption", "MOVE TO")}
            options={TASK_STATUSES.map((key) => ({ id: key, label: taskStatusLabel(t, key) }))}
            value={chosen[0]?.status ?? "todo"}
            onChange={(to) => void moveTasks(chosen, to)}
            open={menu === "bulk-status"}
            onOpenChange={(open) => setMenu(open && chosen.length > 0 ? "bulk-status" : null)}
            triggerLabel={t("machines.tasks.move-to", "Move to")}
          />
          <Button label={t("machines.tasks.start", "Start")} size="sm" disabled={busy || chosen.length === 0} onPress={() => setStartSheet(true)} />
          <Button label={t("machines.tasks.clear", "Clear")} size="sm" variant="ghost" disabled={chosen.length === 0} onPress={() => setSelected(new Set())} />
        </View>
      ) : null}
      {startSheet ? (
        <View style={[styles.selectionBar, styles.sheet, { borderColor: theme.colors.border, backgroundColor: theme.colors.surface }]}>
          <AppText style={styles.name}>{t("machines.tasks.start-count", "Start {count, plural, one {# task} other {# tasks}}", { count: chosen.length })}</AppText>
          <AppText variant="caption" tone="textMuted">
            {t("machines.tasks.start-note", "Each gets its own workspace on the desktop, one after another, in its own project unless you pick one.")}
          </AppText>
          {options === null ? (
            <LoadingState label={t("machines.tasks.loading-agents", "Loading the desktop's agents…")} />
          ) : (
            <>
              <SelectPopover
                label={t("machines.new-session.project", "Project")}
                caption={t("machines.new-session.workspace-caption", "WORK IN")}
                options={[
                  { id: "", label: t("machines.tasks.own-project", "Each task's own project") },
                  ...options.projects.map((project) => ({ id: project.path, label: project.label, hint: project.path })),
                ]}
                value={startProject}
                onChange={setStartProject}
                open={menu === "bulk-project"}
                onOpenChange={(open) => setMenu(open ? "bulk-project" : null)}
              />
              <AgentChips
                label={t("machines.new-session.agent", "Agent")}
                agents={agents}
                selected={chosenAgent ? [chosenAgent] : []}
                onChange={(next) => setStartAgent(next[0] ?? null)}
                single
              />
            </>
          )}
          <View style={styles.actions}>
            <Button label={t("machines.common.cancel", "Cancel")} size="sm" variant="ghost" onPress={() => setStartSheet(false)} />
            <Button label={t("machines.tasks.start", "Start")} size="sm" disabled={busy || !chosenAgent} onPress={() => void startChosen()} />
          </View>
        </View>
      ) : null}
      {moving ? (
        <MoveBar
          label={t("machines.tasks.move-key-to", "Move {key} to", { key: moving.key })}
          current={moving.status}
          statuses={TASK_STATUSES}
          busy={busy}
          onMove={(to) => void moveTasks([moving], to)}
          onCancel={() => setMoving(null)}
        />
      ) : null}
      {note ? <AppText variant="caption" tone="textMuted">{note}</AppText> : null}
      <Feedback message={error} />
    </View>
  );

  if (live.state.status === "loading") {
    return (
      <View style={styles.frame}>
        {controls}
        <LoadingState label={t("machines.tasks.loading", "Loading tasks…")} />
      </View>
    );
  }
  if (live.state.status === "unavailable") {
    const ended = live.state.action === "reconnect";
    return (
      <View style={styles.frame}>
        {controls}
        <View style={styles.padded}>
          <Feedback message={live.state.reason} />
          <Button label={ended ? t("machines.common.start-new-session", "Start new session") : t("machines.common.retry", "Retry")} size="sm" variant="ghost" onPress={ended ? live.reconnect : live.retry} />
        </View>
      </View>
    );
  }

  const { truncated } = live.state.result;
  const open = (task: LiveTask) => router.push(machineTaskPath(deviceId, task.key));
  const filtered = query || assignee !== EVERYONE || label !== ANY_LABEL;
  return (
    <View style={styles.frame}>
      {controls}
      {truncated ? (
        <AppText variant="caption" tone="textMuted" style={styles.padX}>
          {t("machines.tasks.truncated-note", "Showing the 200 most recently changed. Search or filter to narrow it down.")}
        </AppText>
      ) : null}
      {layout === "board" && tasks.length > 0 ? (
        <TaskBoard tasks={tasks} filter={status} moving={moving?.id ?? null} onOpen={open} onMove={setMoving} />
      ) : (
        <FlatList
          data={rows}
          keyExtractor={(row) => (row.kind === "header" ? `h-${row.status}` : row.task.id)}
          style={styles.frame}
          contentContainerStyle={[styles.list, rows.length === 0 ? styles.emptyList : undefined]}
          renderItem={({ item: row }) =>
            row.kind === "header" ? (
              <Control
                accessibilityRole="button"
                accessibilityState={{ expanded: !collapsed.has(row.status) }}
                accessibilityLabel={t("machines.tasks.group-accessibility", "{status}, {count, plural, one {# task} other {# tasks}}", { status: taskStatusLabel(t, row.status), count: row.count })}
                onPress={() =>
                  setCollapsed((current) => {
                    const next = new Set(current);
                    if (next.has(row.status)) next.delete(row.status);
                    else next.add(row.status);
                    return next;
                  })
                }
                style={[styles.groupHeader, { backgroundColor: theme.colors.background, borderColor: theme.colors.border }]}
              >
                <Icon name={collapsed.has(row.status) ? "chevron-right" : "chevron-down"} size={14} />
                <StatusBadge label={taskStatusLabel(t, row.status)} tone={TASK_STATUS_META[row.status].tone} />
                <AppText variant="caption" tone="textMuted">{String(row.count)}</AppText>
              </Control>
            ) : (
              <TaskRow
                task={row.task}
                selecting={selecting}
                selected={selected.has(row.task.id)}
                onOpen={() => open(row.task)}
                onToggle={() => toggle(row.task)}
              />
            )
          }
          ListEmptyComponent={
            filtered ? (
              <EmptyState
                title={t("machines.tasks.no-match-title", "No tasks match")}
                message={t("machines.tasks.no-match-message", "Try other words, another filter or another status.")}
                actionLabel={t("machines.tasks.clear-filters", "Clear filters")}
                onAction={() => {
                  setDraft("");
                  setAssignee(EVERYONE);
                  setLabel(ANY_LABEL);
                }}
              />
            ) : (
              <EmptyState
                title={status === "closed" ? t("machines.tasks.no-closed", "No closed tasks") : t("machines.tasks.no-open", "No open tasks")}
                message={t("machines.tasks.empty-message", "Tasks your organisation creates on the desktop or here appear in this list.")}
                actionLabel={t("machines.new-task.title", "New task")}
                onAction={() => router.push(machineNewTaskPath(deviceId))}
              />
            )
          }
        />
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  frame: { flex: 1, minHeight: 0, gap: spacing.sm },
  controls: { gap: spacing.sm, paddingHorizontal: spacing.md, paddingTop: spacing.sm },
  toolbar: { flexDirection: "row", alignItems: "center", gap: spacing.sm },
  search: { flex: 1, minWidth: 0 },
  list: { paddingBottom: 24 },
  emptyList: { flexGrow: 1 },
  padded: { gap: 12, padding: 16 },
  padX: { paddingHorizontal: spacing.md },
  row: {
    flexDirection: "row",
    alignItems: "flex-start",
    gap: spacing.sm,
    paddingVertical: spacing.sm,
    paddingHorizontal: spacing.md,
    borderBottomWidth: StyleSheet.hairlineWidth,
    minHeight: 44,
  },
  check: { width: 18, height: 18, borderRadius: 4, borderWidth: 1.5, alignItems: "center", justifyContent: "center", marginTop: 2 },
  groupHeader: {
    flexDirection: "row",
    alignItems: "center",
    gap: spacing.sm,
    minHeight: 40,
    paddingHorizontal: spacing.md,
    borderBottomWidth: StyleSheet.hairlineWidth,
  },
  copy: { flex: 1, minWidth: 0, gap: 2 },
  name: { fontWeight: "600" },
  metaRow: { flexDirection: "row", alignItems: "center", gap: 6, minWidth: 0 },
  metaName: { flexShrink: 1, minWidth: 0 },
  board: { gap: spacing.sm, paddingHorizontal: spacing.md, paddingBottom: 24 },
  column: { width: 260, borderRadius: 12, borderWidth: StyleSheet.hairlineWidth, padding: spacing.sm, gap: spacing.sm },
  columnHeader: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  columnBody: { gap: spacing.sm, paddingBottom: spacing.sm },
  card: { gap: 6, padding: spacing.sm, borderRadius: 10, borderWidth: 1 },
  spacer: { flex: 1 },
  chips: { flexDirection: "row", flexWrap: "wrap", gap: spacing.xs },
  moveBar: { gap: spacing.xs, padding: spacing.sm, borderRadius: 10, borderWidth: 1 },
  selectionBar: {
    flexDirection: "row",
    flexWrap: "wrap",
    alignItems: "center",
    gap: spacing.xs,
    padding: spacing.sm,
    borderRadius: 10,
    borderWidth: StyleSheet.hairlineWidth,
  },
  sheet: { flexDirection: "column", alignItems: "stretch" },
  actions: { flexDirection: "row", justifyContent: "flex-end", gap: spacing.sm },
});
