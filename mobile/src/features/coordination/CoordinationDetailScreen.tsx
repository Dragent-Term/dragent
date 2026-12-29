import { useMemo, useState, type ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import { router } from "expo-router";
import { useLingui } from "@lingui/react";
import type { I18n } from "@lingui/core";
import {
  AppText,
  Button,
  EmptyState,
  FormField,
  Icon,
  IconButton,
  StatusBadge,
  TabStrip,
  ConfirmationPanel,
  type StatusTone,
} from "../../components";
import { Screen, ScrollScreen } from "../../layout";
import { useTheme } from "../../theme";
import { spacing } from "../../theme/tokens";
import { usePreview } from "../../preview/PreviewContext";
import { PreviewHeader } from "../../preview/PreviewHeader";
import { PREVIEW_LIMITS } from "../../preview/PreviewStore";
import { selectCoordination, selectMachineTab } from "../../preview/machineSelectors";
import type { PreviewCoordination } from "../../preview/machineTypes";
import type { PreviewTab } from "../../preview/types";
import { Feedback } from "../shared/Feedback";
import { COORDINATION_STATUS } from "./CoordinationArea";
import {
  CoordinationMessageRow,
  coordinationTeamStatusLabel,
} from "../../coordination/CoordinationViews";

type DetailView = "overview" | "activity";

type PlanStatus = PreviewCoordination["plan"][number]["status"];
type FromKind = PreviewCoordination["messages"][number]["from"];

function planStatusLabel(i18n: I18n, status: PlanStatus): string {
  switch (status) {
    case "pending":
      return i18n._({ id: "coordination.status.pending", message: "Pending" });
    case "working":
      return i18n._({ id: "coordination.status.working", message: "Working" });
    case "done":
      return i18n._({ id: "coordination.status.done", message: "Done" });
    case "blocked":
      return i18n._({ id: "coordination.status.blocked", message: "Blocked" });
    case "cancelled":
      return i18n._({ id: "coordination.status.cancelled", message: "Cancelled" });
  }
}

function planStatusTone(status: PlanStatus): StatusTone {
  switch (status) {
    case "pending":
      return "neutral";
    case "working":
      return "working";
    case "done":
      return "success";
    case "blocked":
      return "warning";
    case "cancelled":
      return "neutral";
  }
}

function fromLabelFor(i18n: I18n, from: FromKind): string {
  switch (from) {
    case "lead":
      return i18n._({ id: "coordination.detail.from-lead", message: "Lead" });
    case "you":
      return i18n._({ id: "coordination.detail.from-you", message: "You" });
    case "system":
      return i18n._({ id: "coordination.detail.from-system", message: "System" });
  }
}

const MAX_PARALLEL = PREVIEW_LIMITS.parallelWorkers;

function planState(i18n: I18n, task: PreviewCoordination["plan"][number]): string {
  if (task.status === "pending") {
    return task.dependsOn.length > 0
      ? i18n._({ id: "coordination.detail.state-waiting", message: "waiting" })
      : i18n._({ id: "coordination.detail.state-ready", message: "ready to start" });
  }
  if (task.status === "working")
    return i18n._({ id: "coordination.detail.state-working", message: "working" });
  if (task.status === "done") return i18n._({ id: "coordination.detail.state-done", message: "done" });
  if (task.status === "blocked")
    return i18n._({ id: "coordination.detail.state-blocked", message: "blocked" });
  return i18n._({ id: "coordination.detail.state-cancelled", message: "cancelled" });
}

/** One plan task: title, status word, dependency meta, and its worker tab when set. */
function PlanTaskRow({
  task,
  worker,
  onOpenWorker,
}: {
  task: PreviewCoordination["plan"][number];
  worker: PreviewTab | null;
  onOpenWorker: (tabId: string) => void;
}) {
  const { theme } = useTheme();
  const { i18n } = useLingui();
  const statusLabel = planStatusLabel(i18n, task.status);
  const statusTone = planStatusTone(task.status);
  const state = planState(i18n, task);
  const deps =
    task.dependsOn.length > 0
      ? i18n._({
          id: "coordination.detail.after",
          message: "after {list}",
          values: { list: task.dependsOn.join(", ") },
        })
      : null;
  const meta = deps ? `${state} · ${deps}` : state;
  const openWorkerLabel = i18n._({
    id: "coordination.detail.open-worker",
    message: "Open worker tab for {title}",
    values: { title: task.title },
  });
  // Plain container, not an accessible group: grouping would hide the nested
  // worker button from native screen readers. Title, meta, and status stay
  // individually readable; the button keeps its own label.
  return (
    <View style={[styles.taskRow, { borderColor: theme.colors.border }]}>
      <View style={[styles.icon, { backgroundColor: theme.colors.surfaceRaised, borderColor: theme.colors.border }]}>
        <Icon name="tasks" size={18} tone="text" />
      </View>
      <View style={styles.copy}>
        <AppText style={styles.name} numberOfLines={3}>{task.title}</AppText>
        <AppText variant="caption" tone="textMuted" numberOfLines={2}>
          {meta}
        </AppText>
        {worker ? (
          <AppText variant="caption" tone="textMuted" numberOfLines={1}>{worker.title}</AppText>
        ) : null}
      </View>
      <View style={styles.trailing}>
        <StatusBadge label={statusLabel} tone={statusTone} />
        {worker ? (
          <IconButton name="terminal" label={openWorkerLabel} onPress={() => onOpenWorker(worker.id)} />
        ) : null}
      </View>
    </View>
  );
}

/** One facts row: fixed label plus its value control. */
function FactRow({ label, children }: { label: string; children: ReactNode }) {
  const { theme } = useTheme();
  return (
    <View style={[styles.factRow, { borderColor: theme.colors.border }]}>
      <AppText variant="caption" tone="textMuted" style={styles.factLabel}>{label}</AppText>
      <View style={styles.factValue}>{children}</View>
    </View>
  );
}

/**
 * One coordination: goal, lead, plan with dependencies/workers, facts
 * (parallelism/autostart), message composer, and Stop. Strict desktop
 * ownership via the shared selector; linked tabs open the canonical leaf.
 */
export function CoordinationDetailScreen({
  desktopId,
  coordinationId,
}: {
  desktopId: string;
  coordinationId: string;
}) {
  const { theme } = useTheme();
  const { i18n } = useLingui();
  const preview = usePreview();
  const [view, setView] = useState<DetailView>("overview");
  const [stopping, setStopping] = useState(false);
  const [draft, setDraft] = useState("");
  const [feedback, setFeedback] = useState<string | null>(null);

  const viewOptions = [
    {
      id: "overview" as const,
      label: i18n._({ id: "coordination.view.overview", message: "Overview" }),
      hint: i18n._({ id: "coordination.view.overview-hint", message: "Plan and facts" }),
    },
    {
      id: "activity" as const,
      label: i18n._({ id: "coordination.view.activity", message: "Activity" }),
      hint: i18n._({ id: "coordination.view.activity-hint", message: "Messages with the lead" }),
    },
  ];

  const desktop = preview.desktops.find((entry) => entry.id === desktopId) ?? null;
  const coordination = selectCoordination(preview, desktopId, coordinationId);
  const project = coordination
    ? (preview.projects.find((entry) => entry.id === coordination.projectId) ?? null)
    : null;
  const leadTab = coordination ? selectMachineTab(preview, desktopId, coordination.leadTabId) : null;

  const workers = useMemo(() => {
    const out = new Map<string, PreviewTab>();
    if (!coordination) return out;
    for (const task of coordination.plan) {
      if (!task.tabId || out.has(task.tabId)) continue;
      const worker = selectMachineTab(preview, desktopId, task.tabId);
      if (worker) out.set(task.tabId, worker);
    }
    return out;
  }, [preview, desktopId, coordination]);

  const backToHub = () =>
    router.navigate({ pathname: "/preview/desktop/[desktopId]", params: { desktopId, view: "coordination" } });

  const openTab = (tabId: string) => {
    const tab = selectMachineTab(preview, desktopId, tabId);
    if (!tab || !coordination) return;
    router.push({
      pathname: "/preview/desktop/[desktopId]/project/[projectId]/workspace/[workspaceId]/tab/[tabId]",
      params: { desktopId, projectId: tab.projectId, workspaceId: tab.workspaceId, tabId: tab.id },
    });
  };

  if (!desktop || !coordination) {
    const backLabel = desktop
      ? i18n._({
          id: "coordination.detail.back-to",
          message: "Back to {name}",
          values: { name: desktop.name },
        })
      : i18n._({ id: "coordination.detail.back-to-desktops", message: "Back to desktops" });
    return (
      <View style={[styles.frame, { backgroundColor: theme.colors.background }]}>
        <PreviewHeader
          title={i18n._({ id: "coordination.detail.unavailable-title", message: "Coordination unavailable" })}
          onBack={() => router.replace(desktop ? { pathname: "/preview/desktop/[desktopId]", params: { desktopId: desktop.id } } : "/preview")}
          backLabel={backLabel}
        />
        <Screen maxWidth={1040} contentStyle={styles.content}>
          <EmptyState
            title={i18n._({ id: "coordination.detail.not-found-title", message: "Coordination not found" })}
            message={i18n._({
              id: "coordination.detail.not-found-message",
              message: "This sample coordination is not part of that machine.",
            })}
            actionLabel={i18n._({ id: "coordination.detail.back-to-desktops", message: "Back to desktops" })}
            onAction={() => router.replace("/preview")}
          />
        </Screen>
      </View>
    );
  }

  const statusTone = COORDINATION_STATUS[coordination.status].tone;
  const statusLabel = coordinationTeamStatusLabel(i18n, coordination.status);
  const atWork = coordination.status === "planning" || coordination.status === "running";
  const doneCount = coordination.plan.filter((task) => task.status === "done").length;
  const unknownProject = i18n._({ id: "coordination.list.unknown-project", message: "Unknown project" });

  const send = () => {
    const text = draft.trim();
    if (!text) return;
    if (preview.sendCoordinationMessage(desktopId, coordination.id, text)) {
      setDraft("");
      setFeedback(null);
    } else {
      setFeedback(
        i18n._({
          id: "coordination.detail.send-failed",
          message: "Could not send. Nothing leaves this preview.",
        }),
      );
    }
  };

  return (
    <View style={[styles.frame, { backgroundColor: theme.colors.background }]}>
      <PreviewHeader
        title={coordination.title}
        subtitle={i18n._({
          id: "coordination.detail.subtitle",
          message: "{project} · {status}",
          values: { project: project?.name ?? unknownProject, status: statusLabel },
        })}
        onBack={backToHub}
        backLabel={i18n._({ id: "coordination.detail.back-hub", message: "Back to Agent coordination" })}
        actions={
          atWork ? (
            <IconButton
              name="stop"
              label={i18n._({ id: "coordination.detail.stop", message: "Stop coordination" })}
              onPress={() => setStopping(true)}
            />
          ) : undefined
        }
      />
      {stopping && atWork ? (
        <ConfirmationPanel
          title={i18n._({ id: "coordination.detail.stop-title", message: "Stop coordination?" })}
          message={i18n._({
            id: "coordination.detail.stop-message",
            message: "Unfinished tasks are cancelled. Completed work and the agents' tabs stay available.",
          })}
          actionLabel={i18n._({
            id: "coordination.detail.stop-confirm",
            message: "Stop coordination locally",
          })}
          cancelLabel={i18n._({ id: "coordination.detail.keep-going", message: "Keep going" })}
          onCancel={() => setStopping(false)}
          onConfirm={() => {
            setStopping(false);
            if (!preview.stopCoordination(desktopId, coordination.id))
              setFeedback(
                i18n._({
                  id: "coordination.detail.stop-failed",
                  message: "Could not stop this sample coordination.",
                }),
              );
          }}
        />
      ) : null}
      <TabStrip
        label={i18n._({ id: "coordination.view.label", message: "Coordination view" })}
        options={viewOptions}
        value={view}
        onChange={setView}
      />
      <ScrollScreen maxWidth={1040} contentStyle={styles.content}>
        <AppText variant="caption" tone="textSubtle">
          {i18n._({
            id: "coordination.detail.sample-note",
            message: "Sample coordination · changes stay in this preview.",
          })}
        </AppText>
        {view === "overview" ? (
          <View style={styles.section}>
            <AppText style={styles.goal}>{coordination.goal}</AppText>
            <View style={[styles.leadRow, { borderColor: theme.colors.border }]}>
              <View style={[styles.icon, { backgroundColor: theme.colors.surfaceRaised, borderColor: theme.colors.border }]}>
                <Icon name="agent" size={18} tone="text" />
              </View>
              <View style={styles.copy}>
                <AppText style={styles.name} numberOfLines={2}>
                  {i18n._({ id: "coordination.detail.lead-agent", message: "Lead agent" })}
                </AppText>
                <AppText variant="caption" tone="textMuted" numberOfLines={2}>
                  {leadTab
                    ? leadTab.title
                    : i18n._({
                        id: "coordination.detail.lead-unavailable",
                        message: "Lead tab unavailable",
                      })}
                </AppText>
              </View>
              {leadTab ? (
                <Button
                  label={i18n._({ id: "coordination.detail.open-lead", message: "Open lead tab" })}
                  size="sm"
                  variant="ghost"
                  onPress={() => openTab(leadTab.id)}
                />
              ) : null}
            </View>
            <AppText variant="caption" tone="textMuted">
              {i18n._({
                id: "coordination.detail.facts",
                message: "Facts · {doneCount} of {totalCount} done",
                values: { doneCount, totalCount: coordination.plan.length },
              })}
            </AppText>
            <View>
              <FactRow label={i18n._({ id: "coordination.detail.at-once", message: "At once" })}>
                <View style={styles.stepper}>
                  <Button
                    label="−"
                    size="sm"
                    variant="ghost"
                    accessibilityLabel={i18n._({
                      id: "coordination.detail.fewer-workers",
                      message: "Fewer parallel workers",
                    })}
                    disabled={!atWork || coordination.parallelism <= 1}
                    onPress={() => {
                      preview.configureCoordination(desktopId, coordination.id, {
                        parallelism: coordination.parallelism - 1,
                      });
                    }}
                  />
                  <AppText numberOfLines={1}>
                    {i18n._({
                      id: "coordination.detail.per-agent",
                      message: "{count} per agent",
                      values: { count: coordination.parallelism },
                    })}
                  </AppText>
                  <Button
                    label="+"
                    size="sm"
                    variant="ghost"
                    accessibilityLabel={i18n._({
                      id: "coordination.detail.more-workers",
                      message: "More parallel workers",
                    })}
                    disabled={!atWork || coordination.parallelism >= MAX_PARALLEL}
                    onPress={() => {
                      preview.configureCoordination(desktopId, coordination.id, {
                        parallelism: coordination.parallelism + 1,
                      });
                    }}
                  />
                </View>
              </FactRow>
              <FactRow label={i18n._({ id: "coordination.detail.next-tasks", message: "Next tasks" })}>
                <View style={styles.stepper}>
                  <AppText numberOfLines={1}>
                    {coordination.autoStart
                      ? i18n._({ id: "coordination.detail.auto-on", message: "Start on their own" })
                      : i18n._({ id: "coordination.detail.auto-off", message: "Wait for the lead" })}
                  </AppText>
                  <Button
                    label={
                      coordination.autoStart
                        ? i18n._({ id: "coordination.detail.turn-off", message: "Turn off" })
                        : i18n._({ id: "coordination.detail.turn-on", message: "Turn on" })
                    }
                    size="sm"
                    variant="ghost"
                    disabled={!atWork}
                    onPress={() => {
                      preview.configureCoordination(desktopId, coordination.id, {
                        autoStart: !coordination.autoStart,
                      });
                    }}
                  />
                </View>
              </FactRow>
            </View>
            <AppText variant="caption" tone="textMuted">
              {i18n._({ id: "coordination.detail.plan", message: "Plan" })}
            </AppText>
            {coordination.plan.length === 0 ? (
              <EmptyState
                title={i18n._({ id: "coordination.detail.no-plan-title", message: "No plan yet" })}
                message={i18n._({
                  id: "coordination.detail.no-plan-message",
                  message: "The lead is still planning.",
                })}
              />
            ) : (
              <View>
                {coordination.plan.map((task) => (
                  <PlanTaskRow
                    key={task.id}
                    task={task}
                    worker={task.tabId ? (workers.get(task.tabId) ?? null) : null}
                    onOpenWorker={openTab}
                  />
                ))}
              </View>
            )}
          </View>
        ) : (
          <View style={styles.section}>
            {coordination.messages.length === 0 ? (
              <EmptyState
                title={i18n._({ id: "coordination.detail.no-activity-title", message: "No activity yet" })}
                message={i18n._({
                  id: "coordination.detail.no-activity-message",
                  message: "Messages with the lead appear here.",
                })}
              />
            ) : (
              <View>
                {coordination.messages.map((message) => {
                  const from = fromLabelFor(i18n, message.from);
                  const date = new Date(message.at).toLocaleString();
                  return (
                    <CoordinationMessageRow
                      key={message.id}
                      message={{
                        key: message.id,
                        header: i18n._({
                          id: "coordination.detail.message-header",
                          message: "{from}, {date}",
                          values: { from, date },
                        }),
                        body: message.body,
                        accessibilityLabel: i18n._({
                          id: "coordination.detail.message-a11y",
                          message: "{from}, {date}: {body}",
                          values: { from, date, body: message.body },
                        }),
                      }}
                    />
                  );
                })}
              </View>
            )}
            <FormField
              label={i18n._({ id: "coordination.detail.message-label", message: "Message the lead" })}
              value={draft}
              onChangeText={(text) => {
                setDraft(text);
              }}
              autoCapitalize="sentences"
              returnKeyType="send"
              placeholder={i18n._({ id: "coordination.detail.message-placeholder", message: "Ask the lead…" })}
              hint={i18n._({
                id: "coordination.detail.message-hint",
                message: "Your message is added to this sample activity.",
              })}
              onSubmitEditing={() => {
                if (draft.trim()) send();
              }}
            />
            <View style={styles.actions}>
              <Button
                label={i18n._({ id: "coordination.detail.send", message: "Send to lead" })}
                disabled={!draft.trim()}
                onPress={send}
              />
            </View>
            <Feedback message={feedback} />
          </View>
        )}
      </ScrollScreen>
    </View>
  );
}

const styles = StyleSheet.create({
  frame: { flex: 1 },
  content: { gap: spacing.md },
  section: { gap: spacing.md },
  goal: { fontWeight: "600" },
  leadRow: {
    borderBottomWidth: 1,
    flexDirection: "row",
    flexWrap: "wrap",
    alignItems: "center",
    gap: spacing.md,
    paddingVertical: spacing.sm,
    paddingHorizontal: spacing.xs,
  },
  icon: {
    width: 36,
    height: 36,
    borderRadius: 10,
    borderWidth: 1,
    alignItems: "center",
    justifyContent: "center",
    flexShrink: 0,
  },
  copy: { flexGrow: 1, flexShrink: 1, flexBasis: 160, minWidth: 0, gap: 2 },
  trailing: { flexDirection: "row", alignItems: "center", gap: spacing.sm, marginLeft: "auto" },
  name: { fontWeight: "600" },
  factRow: {
    borderBottomWidth: 1,
    flexDirection: "row",
    alignItems: "center",
    gap: spacing.md,
    paddingVertical: spacing.sm,
    paddingHorizontal: spacing.xs,
  },
  factLabel: { width: 84, flexShrink: 0 },
  factValue: { flex: 1, minWidth: 0 },
  stepper: { flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: spacing.sm },
  taskRow: {
    borderBottomWidth: 1,
    flexDirection: "row",
    flexWrap: "wrap",
    alignItems: "center",
    gap: spacing.md,
    paddingVertical: spacing.sm,
    paddingHorizontal: spacing.xs,
  },
  messageRow: { borderBottomWidth: 1, gap: 2, paddingVertical: spacing.sm, paddingHorizontal: spacing.xs },
  actions: { flexDirection: "row", flexWrap: "wrap", gap: spacing.sm },
});
