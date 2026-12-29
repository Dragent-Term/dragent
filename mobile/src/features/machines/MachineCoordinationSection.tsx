import { useMemo, useState } from "react";
import { useLingui } from "@lingui/react";
import { FlatList, StyleSheet, View } from "react-native";
import { router } from "expo-router";
import { AppText, Button, EmptyState, Icon, LoadingState, TabStrip } from "../../components";
import { useResponsiveLayout } from "../../layout/useResponsiveLayout";
import { spacing } from "../../theme/tokens";
import { Feedback } from "../shared/Feedback";
import { useLiveCoordinationList } from "../../coordination/useLiveCoordination";
import { machineCoordinationDetailPath, machineNewCoordinationPath } from "../../machines/routes";
import { useMachine } from "../../machines/MachineContext";
import { projectLabelForPath } from "../../machines/machineCatalog";
import {
  COORDINATION_FILTER_OPTIONS,
  CoordinationListRow,
  CoordinationTruncatedNotice,
  matchesCoordinationFilter,
  type CoordinationFilter,
} from "../../coordination/CoordinationViews";

/**
 * Live agent-coordination section for the machine hub. Readonly: the shared
 * All/Active/Finished filter narrows the live list client-side, rows open
 * the live detail route. Ineligible moments (offline, ended session,
 * reconnecting, background) show a meaningful hold with retry or a new
 * session — never stale output, never sample content, never a false empty.
 */
export function MachineCoordinationSection({ deviceId }: { deviceId: string }) {
  const machine = useMachine();
  const { i18n } = useLingui();
  const t = (id: string, message: string, values?: Record<string, string | number>): string =>
    values === undefined ? i18n._({ id, message }) : i18n._({ id, message, values });
  const layout = useResponsiveLayout();
  const live = useLiveCoordinationList();
  const [filter, setFilter] = useState<CoordinationFilter>("all");

  const items = useMemo(() => {
    if (live.state.status !== "live") return null;
    return [...live.state.result.items]
      .filter((item) => matchesCoordinationFilter(item.status, filter))
      .sort((a, b) => b.updated_at - a.updated_at);
  }, [live.state, filter]);

  if (live.state.status === "loading") {
    return <LoadingState label={t("machines.coordination.loading", "Loading live coordination…")} />;
  }

  if (live.state.status === "unavailable" && items === null) {
    const ended = live.state.action === "reconnect";
    return (
      <View style={styles.padded}>
        <Feedback message={live.state.reason} />
        <Button
          label={ended ? t("machines.common.start-new-session", "Start new session") : t("machines.common.retry", "Retry")}
          size="sm"
          variant="ghost"
          onPress={ended ? live.reconnect : live.retry}
        />
      </View>
    );
  }

  if (items === null) {
    return <LoadingState label={t("machines.coordination.loading", "Loading live coordination…")} />;
  }

  const truncated = live.state.status === "live" && live.state.result.truncated;
  const all = live.state.status === "live" ? live.state.result.items : [];
  const active = all.filter((item) => item.status === "planning" || item.status === "running").length;
  const waiting = all.filter((item) => item.needs_user).length;
  const counts = [t("machines.coordination.active-count", "{count} active", { count: active }), ...(waiting > 0 ? [t("machines.coordination.need-you-count", "{count, plural, one {# needs you} other {# need you}}", { count: waiting })] : [])].join(" · ");
  const gutter = { paddingHorizontal: layout.gutter };
  return (
    <View style={styles.frame}>
      <View style={[styles.toolbar, gutter]}>
        <View style={styles.grow}>
          <AppText style={styles.heading}>{t("machines.coordination.heading", "Agent coordination")}</AppText>
          <AppText variant="caption" tone="textMuted" numberOfLines={1}>{counts}</AppText>
        </View>
        <Button
          label={t("machines.coordination.new", "New")}
          size="sm"
          leading={<Icon name="plus" size={16} />}
          accessibilityLabel={t("machines.coordination.new-coordination", "New coordination")}
          onPress={() => router.push(machineNewCoordinationPath(deviceId))}
        />
      </View>
      <TabStrip
        label={t("machines.coordination.filter-label", "Coordination filter")}
        options={COORDINATION_FILTER_OPTIONS.map((entry) => entry.id === "all"
          ? { ...entry, label: t("machines.coordination.filter.all", "All"), hint: t("machines.coordination.filter.all-hint", "All coordinations") }
          : entry.id === "active"
            ? { ...entry, label: t("machines.coordination.filter.active", "Active"), hint: t("machines.coordination.filter.active-hint", "Planning or running coordinations") }
            : { ...entry, label: t("machines.coordination.filter.finished", "Finished"), hint: t("machines.coordination.filter.finished-hint", "Done or stopped coordinations") })}
        value={filter}
        onChange={setFilter}
      />
      {truncated ? (
        <View style={gutter}>
          <CoordinationTruncatedNotice />
        </View>
      ) : null}
      <FlatList
        data={items}
        keyExtractor={(item) => item.id}
        style={styles.fill}
        contentContainerStyle={[styles.list, gutter, items.length === 0 ? styles.emptyList : undefined]}
        ItemSeparatorComponent={Separator}
        renderItem={({ item }) => (
          <CoordinationListRow
            row={{
              key: item.id,
              id: item.id,
              title: item.title,
              goal: projectLabelForPath(machine.catalog.status === "live" ? machine.catalog.catalog : null, item.project_path),
              meta: [
                ...(item.running_count > 0 ? [t("machines.coordination.running-count", "{count} running", { count: item.running_count })] : []),
                ...(item.blocked_count > 0 ? [t("machines.coordination.blocked-count", "{count} blocked", { count: item.blocked_count })] : []),
                t("machines.coordination.updated", "updated {ago}", { ago: ago(t, item.updated_at) }),
              ].join(" · "),
              doneCount: item.done_count,
              totalCount: item.task_count,
              status: item.status,
              needsYou: item.needs_user,
            }}
            onOpen={(teamId) => {
              router.push(machineCoordinationDetailPath(deviceId, teamId));
            }}
          />
        )}
        ListEmptyComponent={
          filter === "all" ? (
            <EmptyState
              title={t("machines.coordination.empty-title", "No coordination yet")}
              message={t("machines.coordination.empty-message", "Start one here: a lead agent plans your goal and hands the parts to worker agents on the desktop.")}
              actionLabel={t("machines.coordination.new-coordination", "New coordination")}
              onAction={() => router.push(machineNewCoordinationPath(deviceId))}
            />
          ) : (
            <EmptyState
              title={t("machines.coordination.no-filtered", "No {kind} coordination", { kind: filter === "active" ? t("machines.coordination.active-lower", "active") : t("machines.coordination.finished-lower", "finished") })}
              message={t("machines.coordination.no-filtered-message", "Try another filter.")}
              actionLabel={t("machines.coordination.show-all", "Show all")}
              onAction={() => setFilter("all")}
            />
          )
        }
      />
    </View>
  );
}

function Separator() {
  return <View style={styles.separator} />;
}

type TFn = (id: string, message: string, values?: Record<string, string | number>) => string;

/** "just now", "5 min ago", "3 h ago", "2 d ago". */
export function ago(t: TFn, ms: number): string {
  const seconds = Math.max(0, (Date.now() - ms) / 1000);
  if (seconds < 60) return t("machines.coordination.ago-now", "just now");
  if (seconds < 3600) return t("machines.coordination.ago-minutes", "{count} min ago", { count: Math.floor(seconds / 60) });
  if (seconds < 86_400) return t("machines.coordination.ago-hours", "{count} h ago", { count: Math.floor(seconds / 3600) });
  return t("machines.coordination.ago-days", "{count} d ago", { count: Math.floor(seconds / 86_400) });
}

const styles = StyleSheet.create({
  frame: { flex: 1, minHeight: 0 },
  fill: { flex: 1, minHeight: 0 },
  list: { paddingTop: spacing.md, paddingBottom: spacing.xl },
  emptyList: { flexGrow: 1 },
  separator: { height: spacing.sm },
  padded: { gap: 12, padding: 16 },
  toolbar: { flexDirection: "row", alignItems: "center", gap: spacing.md, paddingVertical: spacing.md },
  heading: { fontWeight: "600" },
  grow: { flex: 1, minWidth: 0 },
});
