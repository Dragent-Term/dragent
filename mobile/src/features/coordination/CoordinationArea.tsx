import { useMemo, useState } from "react";
import { FlatList, StyleSheet } from "react-native";
import { router } from "expo-router";
import { useLingui } from "@lingui/react";
import type { I18n } from "@lingui/core";
import { AppText, EmptyState, TabStrip } from "../../components";
import { Screen } from "../../layout";
import { spacing } from "../../theme/tokens";
import { usePreview } from "../../preview/PreviewContext";
import type { PreviewCoordination } from "../../preview/machineTypes";
import {
  COORDINATION_STATUS_META,
  CoordinationListRow,
  matchesCoordinationFilter,
  type CoordinationFilter,
  type CoordinationRowModel,
} from "../../coordination/CoordinationViews";

export const COORDINATION_STATUS = COORDINATION_STATUS_META;

interface CoordinationRow {
  key: string;
  coordination: PreviewCoordination;
  projectName: string | null;
  doneCount: number;
  totalCount: number;
}

function toSharedRow(i18n: I18n, row: CoordinationRow): CoordinationRowModel {
  const projectName =
    row.projectName ?? i18n._({ id: "coordination.list.unknown-project", message: "Unknown project" });
  return {
    key: row.key,
    id: row.coordination.id,
    title: row.coordination.title,
    goal: row.coordination.goal,
    meta: i18n._({
      id: "coordination.list.meta",
      message: "{projectName} · {doneCount} of {totalCount} done",
      values: { projectName, doneCount: row.doneCount, totalCount: row.totalCount },
    }),
    doneCount: row.doneCount,
    totalCount: row.totalCount,
    status: row.coordination.status,
  };
}

/**
 * Agent-coordination area for the machine hub: filter (All/Active/Finished)
 * plus a virtualized list of this desktop's coordinations. Choosing a row
 * opens the coordination detail route; the hub owns all chrome and routes.
 */
export function CoordinationArea({ desktopId }: { desktopId: string }) {
  const { i18n } = useLingui();
  const preview = usePreview();
  const [filter, setFilter] = useState<CoordinationFilter>("all");

  const desktop = preview.desktops.find((entry) => entry.id === desktopId) ?? null;

  const filterOptions = [
    {
      id: "all" as const,
      label: i18n._({ id: "coordination.filter.all", message: "All" }),
      hint: i18n._({ id: "coordination.filter.all-hint", message: "All coordinations" }),
    },
    {
      id: "active" as const,
      label: i18n._({ id: "coordination.filter.active", message: "Active" }),
      hint: i18n._({ id: "coordination.filter.active-hint", message: "Planning or running coordinations" }),
    },
    {
      id: "finished" as const,
      label: i18n._({ id: "coordination.filter.finished", message: "Finished" }),
      hint: i18n._({ id: "coordination.filter.finished-hint", message: "Done or stopped coordinations" }),
    },
  ];

  const rows = useMemo<CoordinationRow[]>(() => {
    if (!desktop) return [];
    return preview.coordinations
      .filter((coordination) => coordination.desktopId === desktop.id && matchesCoordinationFilter(coordination.status, filter))
      .map((coordination) => {
        const project = preview.projects.find(
          (entry) => entry.id === coordination.projectId && entry.desktopId === desktop.id,
        );
        return {
          key: coordination.id,
          coordination,
          projectName: project?.name ?? null,
          doneCount: coordination.plan.filter((task) => task.status === "done").length,
          totalCount: coordination.plan.length,
        };
      });
  }, [preview, desktop, filter]);

  const sharedRows = useMemo<CoordinationRowModel[]>(
    () => rows.map((row) => toSharedRow(i18n, row)),
    [rows, i18n],
  );

  const openCoordination = (coordinationId: string) =>
    router.push({
      pathname: "/preview/desktop/[desktopId]/coordination/[coordinationId]",
      params: { desktopId, coordinationId },
    });

  if (!desktop) {
    return (
      <Screen maxWidth={1040} contentStyle={styles.content}>
        <EmptyState
          title={i18n._({ id: "coordination.list.machine-not-found", message: "Machine not found" })}
          message={i18n._({
            id: "coordination.list.machine-gone",
            message: "This sample machine is no longer available.",
          })}
        />
      </Screen>
    );
  }

  const emptyFilteredTitle =
    filter === "active"
      ? i18n._({ id: "coordination.list.empty-active-title", message: "No active coordination" })
      : i18n._({ id: "coordination.list.empty-finished-title", message: "No finished coordination" });

  return (
    <Screen maxWidth={1040} contentStyle={styles.content}>
      <AppText variant="caption" tone="textMuted">
        {i18n._({
          id: "coordination.list.help",
          message: "Sample coordination on {name}. Plans run locally in this preview.",
          values: { name: desktop.name },
        })}
      </AppText>
      <TabStrip
        label={i18n._({ id: "coordination.filter.label", message: "Coordination filter" })}
        options={filterOptions}
        value={filter}
        onChange={setFilter}
      />
      <FlatList
        style={styles.list}
        data={sharedRows}
        keyExtractor={(item) => item.key}
        renderItem={({ item }) => <CoordinationListRow row={item} onOpen={openCoordination} />}
        keyboardShouldPersistTaps="handled"
        contentContainerStyle={[styles.listContent, sharedRows.length === 0 ? styles.emptyList : undefined]}
        ListEmptyComponent={
          filter === "all" ? (
            <EmptyState
              title={i18n._({ id: "coordination.list.empty-title", message: "No coordination yet" })}
              message={i18n._({
                id: "coordination.list.empty-message",
                message: "Sample multi-agent work appears here.",
              })}
            />
          ) : (
            <EmptyState
              title={emptyFilteredTitle}
              message={i18n._({
                id: "coordination.list.empty-filter-message",
                message: "Try another filter.",
              })}
              actionLabel={i18n._({ id: "coordination.list.show-all", message: "Show all" })}
              onAction={() => setFilter("all")}
            />
          )
        }
      />
    </Screen>
  );
}

const styles = StyleSheet.create({
  content: { gap: spacing.md },
  list: { flex: 1, minHeight: 0 },
  listContent: { paddingBottom: spacing.xl },
  emptyList: { flexGrow: 1 },
});
