import { useMemo, useState } from "react";
import { useLingui } from "@lingui/react";
import { SectionList, StyleSheet, View } from "react-native";
import { router } from "expo-router";
import { AgentMark, AppText, EmptyState, StatusBadge } from "../../components";
import { Icon } from "../../components/Icon";
import { SearchField } from "../../components/SearchField";
import { OptionRow, SelectPopover } from "../../components";

const ANY_AGENT = "__any__";
import { ResourceRow } from "../../components/ResourceRow";
import { useTheme } from "../../theme";
import { spacing } from "../../theme/tokens";
import type { RelayCatalog, RelayTab } from "../../transport/relayCatalog";
import { shownAgent } from "../../transport/relayCatalog";
import { countNeeds, mostUrgent, statusDot, tabNeed, type NeedCounts } from "../../machines/attention";
import { needLabelLocalized, needsSummaryLocalized } from "./MachineRows";

type TFn = (id: string, message: string, values?: Record<string, string | number>) => string;
import { machineCoordinationDetailPath, machineTabPath, machineWorkspacePath } from "../../machines/routes";
import { usePinnedWorkspaces } from "../../machines/pins";
import { useWorkspaceActions } from "./WorkspaceActions";
import {
  DIRECTORY_SORTS,
  PINNED_SECTION,
  directoryTeams,
  type DirectoryTeam,
  STATUS_FILTERS,
  directoryAgents,
  workspaceDirectory,
  type DirectorySort,
  type DirectoryWorkspace,
  type StatusFilter,
} from "../../machines/workspaceDirectory";

/** Agents shown on a row before "+N". */
const MAX_MARKS = 3;

function agentName(kind: string): string {
  const known: Record<string, string> = {
    claude: "Claude Code", codex: "Codex", opencode: "OpenCode", gemini: "Gemini",
    dragent: "Dragent", cursor: "Cursor", copilot: "Copilot", amp: "Amp", qwen: "Qwen",
  };
  return known[kind.toLowerCase()] ?? kind;
}

/** "Codex · Fix auth needs your input": what the workspace waits on. */
function waitingLine(t: TFn, workspace: DirectoryWorkspace): string | null {
  const tab = workspace.tabs.find((candidate) => candidate.id === workspace.openTabId);
  if (!tab) return null;
  const need = tabNeed(tab);
  if (!need) return null;
  const agent = shownAgent(tab);
  const who = agent ? t("machines.directory.waiting-who", "{agent} · ", { agent: agentName(agent) }) : "";
  const what = need === "needs_input" ? t("machines.directory.needs-input", "needs your input") : need === "failed" ? t("machines.directory.failed", "failed") : t("machines.directory.finished-review", "finished · ready to review");
  return t("machines.directory.waiting-line", "{who}{title} {what}", { who, title: tab.title || t("machines.common.tab", "Tab"), what });
}

function statusFilterLabel(t: TFn, id: StatusFilter): string {
  switch (id) {
    case "all": return t("machines.directory.filter.all", "All workspaces");
    case "needs_you": return t("machines.directory.filter.needs-you", "Needs you");
    case "working": return t("machines.directory.filter.working", "Working");
    case "review": return t("machines.directory.filter.review", "To review");
    case "failed": return t("machines.directory.filter.failed", "Failed");
  }
}

function directorySortLabel(t: TFn, id: DirectorySort): string {
  switch (id) {
    case "attention": return t("machines.directory.sort.attention", "Needs you first");
    case "active": return t("machines.directory.sort.active", "Most active");
    case "name": return t("machines.directory.sort.name", "Name");
  }
}

function agentKinds(tabs: readonly RelayTab[]): string[] {
  const kinds: string[] = [];
  for (const tab of tabs) {
    const kind = (shownAgent(tab) ?? "").trim().toLowerCase();
    if (kind && !kinds.includes(kind)) kinds.push(kind);
  }
  return kinds;
}

function WorkspaceRow({ deviceId, workspace, onActions }: {
  deviceId: string;
  workspace: DirectoryWorkspace;
  onActions: (workspace: DirectoryWorkspace) => void;
}) {
  const { theme } = useTheme();
  const { i18n } = useLingui();
  const t = (id: string, message: string, values?: Record<string, string | number>): string =>
    values === undefined ? i18n._({ id, message }) : i18n._({ id, message, values });
  const waiting = waitingLine(t, workspace);
  const urgent = mostUrgent(workspace.needs);
  const kinds = agentKinds(workspace.tabs);
  const working = workspace.needs.working;
  const detail = waiting
    ?? [workspace.branch, t("machines.directory.tab-count", "{count, plural, one {# tab} other {# tabs}}", { count: workspace.tabs.length }), working > 0 ? t("machines.directory.working-count", "{count} working", { count: working }) : null]
      .filter(Boolean)
      .join(" · ");
  const summary = needsSummaryLocalized(t, workspace.needs);
  return (
    <ResourceRow
      icon="branch"
      dot={statusDot(workspace.needs)}
      title={workspace.name}
      detail={detail}
      accessibilityLabel={t("machines.directory.workspace-accessibility", "{name}, branch {branch}{summary}. Opens {target}.", { name: workspace.name, branch: workspace.branch, summary: summary ? t("machines.directory.comma-summary", ", {summary}", { summary }) : "", target: workspace.openTabId === null ? t("machines.directory.opens-workspace", "the workspace") : t("machines.directory.opens-tab", "its tab") })}
      accessibilityHint={t("machines.directory.long-press-hint", "Long-press to pin or delete it")}
      onLongPress={() => onActions(workspace)}
      onPress={() =>
        router.push(
          workspace.openTabId === null
            ? machineWorkspacePath(deviceId, workspace.key)
            : machineTabPath(deviceId, workspace.openTabId),
        )
      }
      trailing={
        urgent ? (
          <StatusBadge label={needLabelLocalized(t, urgent, workspace.needs)} tone={urgent === "review" ? "success" : "danger"} />
        ) : kinds.length > 0 ? (
          <View style={styles.marks} accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
            {kinds.slice(0, MAX_MARKS).map((kind, index) => (
              <View
                key={kind}
                style={[
                  styles.mark,
                  { marginLeft: index === 0 ? 0 : -6, borderColor: theme.colors.background, backgroundColor: theme.colors.surface },
                ]}
              >
                <AgentMark agent={kind} size={16} />
              </View>
            ))}
            {kinds.length > MAX_MARKS ? (
              <AppText variant="caption" tone="textMuted" style={styles.more}>+{kinds.length - MAX_MARKS}</AppText>
            ) : null}
          </View>
        ) : undefined
      }
    />
  );
}

/**
 * One coordination (an agent team): its lead and workers' workspaces as a
 * single row, marked as coordination work, opening the coordination.
 */
function TeamRow({ deviceId, team }: { deviceId: string; team: DirectoryTeam }) {
  const { theme } = useTheme();
  const { i18n } = useLingui();
  const t = (id: string, message: string, values?: Record<string, string | number>): string =>
    values === undefined ? i18n._({ id, message }) : i18n._({ id, message, values });
  const urgent = mostUrgent(team.needs);
  const working = team.needs.working;
  const detail = [
    t("machines.directory.coordination", "Coordination"),
    t("machines.directory.workspace-count", "{count, plural, one {# workspace} other {# workspaces}}", { count: team.workspaces.length }),
    working > 0 ? t("machines.directory.working-count", "{count} working", { count: working }) : null,
  ].filter(Boolean).join(" · ");
  const summary = needsSummaryLocalized(t, team.needs);
  return (
    <ResourceRow
      icon="workflow"
      dot={statusDot(team.needs)}
      title={team.title}
      detail={detail}
      accessibilityLabel={t("machines.directory.team-accessibility", "Coordination {title}, {count}{summary}. Opens the coordination.", { title: team.title, count: t("machines.directory.workspace-count", "{count, plural, one {# workspace} other {# workspaces}}", { count: team.workspaces.length }), summary: summary ? t("machines.directory.comma-summary", ", {summary}", { summary }) : "" })}
      onPress={() => router.push(machineCoordinationDetailPath(deviceId, team.id))}
      trailing={
        urgent ? (
          <StatusBadge label={needLabelLocalized(t, urgent, team.needs)} tone={urgent === "review" ? "success" : "danger"} />
        ) : team.agents.length > 0 ? (
          <View style={styles.marks} accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
            {team.agents.slice(0, MAX_MARKS).map((kind, index) => (
              <View
                key={kind}
                style={[
                  styles.mark,
                  { marginLeft: index === 0 ? 0 : -6, borderColor: theme.colors.background, backgroundColor: theme.colors.surface },
                ]}
              >
                <AgentMark agent={kind} size={16} />
              </View>
            ))}
          </View>
        ) : undefined
      }
    />
  );
}

type ListRow =
  | { kind: "team"; key: string; team: DirectoryTeam }
  | { kind: "workspace"; key: string; workspace: DirectoryWorkspace };

interface ListSection {
  key: string;
  title: string;
  /** Its workspaces, a coordination's included. */
  count: number;
  needs: NeedCounts;
  data: ListRow[];
}

/**
 * Every workspace on the desktop in one list, grouped under its project and
 * searchable. A workspace opens straight onto its tab (the one waiting for
 * you first); the project level is a heading, not a screen to go through.
 */
export function WorkspaceDirectory({
  deviceId,
  catalog,
  header,
  initialStatus = "all",
}: {
  deviceId: string;
  catalog: RelayCatalog;
  header?: React.ReactNode;
  /** Where the status filter starts (home's "3 ready to review" opens it on "To review"). */
  initialStatus?: StatusFilter;
}) {
  const { theme } = useTheme();
  const { i18n } = useLingui();
  const t = (id: string, message: string, values?: Record<string, string | number>): string =>
    values === undefined ? i18n._({ id, message }) : i18n._({ id, message, values });
  const [query, setQuery] = useState("");
  const [status, setStatus] = useState<StatusFilter>(initialStatus);
  const [agent, setAgent] = useState<string>(ANY_AGENT);
  const [sort, setSort] = useState<DirectorySort>("attention");
  const [menu, setMenu] = useState<"status" | "agent" | "sort" | null>(null);
  const agents = useMemo(() => directoryAgents(catalog), [catalog]);
  const chosenAgent = agents.includes(agent) ? agent : ANY_AGENT;
  const filtered = query.trim() !== "" || status !== "all" || chosenAgent !== ANY_AGENT;
  const pinned = usePinnedWorkspaces(deviceId);
  const actions = useWorkspaceActions(deviceId, pinned);
  const sections = useMemo(
    () =>
      workspaceDirectory(catalog, query, { status, agent: chosenAgent === ANY_AGENT ? null : chosenAgent, sort, pinned })
        .map((section) => ({ ...section, data: section.data.filter((workspace) => !actions.hidden.has(workspace.key)) }))
        .filter((section) => section.data.length > 0 || section.key !== PINNED_SECTION),
    [catalog, query, status, chosenAgent, sort, pinned, actions.hidden],
  );
  const total = catalog.workspaces.length;
  // Coordination work shows once per coordination, as one row at the top of
  // its project, while the list isn't searched or filtered (then its
  // workspaces show among the rest).
  const listed = useMemo((): ListSection[] => {
    const teams = filtered ? [] : directoryTeams(catalog, pinned);
    const out: ListSection[] = sections.map((section) => {
      const own = section.key === PINNED_SECTION ? [] : teams.filter((team) => team.projectKey === section.key);
      return {
        ...section,
        count: section.data.length + own.reduce((sum, team) => sum + team.workspaces.length, 0),
        data: [
          ...own.map((team): ListRow => ({ kind: "team", key: `team:${team.id}`, team })),
          ...section.data.map((workspace): ListRow => ({ kind: "workspace", key: workspace.key, workspace })),
        ],
      };
    });
    // A coordination whose project isn't listed goes with the other workspaces.
    const placed = new Set(out.map((section) => section.key));
    const homeless = teams.filter((team) => !placed.has(team.projectKey) || team.projectKey === PINNED_SECTION);
    if (homeless.length > 0) {
      const rows = homeless.map((team): ListRow => ({ kind: "team", key: `team:${team.id}`, team }));
      const other = out.find((section) => section.key === "");
      if (other) other.data.unshift(...rows);
      else out.push({ key: "", title: t("machines.directory.other-workspaces", "Other workspaces"), count: homeless.reduce((sum, team) => sum + team.workspaces.length, 0), needs: countNeeds(homeless.flatMap((team) => team.workspaces.flatMap((workspace) => workspace.tabs))), data: rows });
    }
    return out.filter((section) => section.data.length > 0 || section.key !== PINNED_SECTION);
  }, [sections, filtered, catalog, pinned]);
  return (
    <SectionList
      sections={listed}
      keyExtractor={(row) => row.key}
      style={styles.list}
      contentContainerStyle={styles.content}
      keyboardShouldPersistTaps="handled"
      keyboardDismissMode="on-drag"
      stickySectionHeadersEnabled
      ListHeaderComponent={
        <View style={styles.top}>
          {header}
          {total > 0 ? (
            <SearchField
              label={t("machines.directory.search-label", "Search workspaces")}
              placeholder={t("machines.directory.search-placeholder", "Search {count}, branches, tabs…", { count: t("machines.directory.workspace-count", "{count, plural, one {# workspace} other {# workspaces}}", { count: total }) })}
              value={query}
              onChangeText={setQuery}
              clearButtonMode="while-editing"
            />
          ) : null}
          {total > 0 ? (
            <OptionRow accessibilityLabel={t("machines.directory.filter-sort-label", "Filter and sort workspaces")}>
              <SelectPopover
                label={t("machines.directory.status-label", "Status")}
                caption={t("machines.directory.status-caption", "SHOW")}
                options={STATUS_FILTERS.map((entry) => ({ id: entry.id, label: statusFilterLabel(t, entry.id) }))}
                value={status}
                onChange={setStatus}
                open={menu === "status"}
                onOpenChange={(open) => setMenu(open ? "status" : null)}
              />
              {agents.length > 0 ? (
                <SelectPopover
                  label={t("machines.directory.agent-label", "Agent")}
                  caption={t("machines.directory.agent-caption", "AGENT")}
                  options={[{ id: ANY_AGENT, label: t("machines.directory.any-agent", "Any agent") }, ...agents.map((kind) => ({ id: kind, label: agentName(kind) }))]}
                  value={chosenAgent}
                  onChange={setAgent}
                  open={menu === "agent"}
                  onOpenChange={(open) => setMenu(open ? "agent" : null)}
                />
              ) : null}
              <SelectPopover
                label={t("machines.directory.sort-label", "Sort")}
                caption={t("machines.directory.sort-caption", "SORT BY")}
                options={DIRECTORY_SORTS.map((entry) => ({ id: entry.id, label: directorySortLabel(t, entry.id) }))}
                value={sort}
                onChange={setSort}
                open={menu === "sort"}
                onOpenChange={(open) => setMenu(open ? "sort" : null)}
              />
            </OptionRow>
          ) : null}
        </View>
      }
      renderSectionHeader={({ section }) => {
        const urgent = mostUrgent(section.needs);
        return (
          <View style={[styles.sectionHeader, { backgroundColor: theme.colors.background }]}>
            <View style={styles.sectionName}>
              {section.key === PINNED_SECTION ? <Icon name="pin" size={13} tone="textMuted" /> : null}
              <AppText variant="caption" style={styles.sectionTitle} numberOfLines={1}>
                {section.key === PINNED_SECTION ? t("machines.directory.pinned", "Pinned") : section.title}
              </AppText>
            </View>
            <AppText variant="caption" tone={urgent === "needs_input" || urgent === "failed" ? "danger" : "textSubtle"}>
              {urgent ? needLabelLocalized(t, urgent, section.needs) : t("machines.directory.workspace-count", "{count, plural, one {# workspace} other {# workspaces}}", { count: section.count })}
            </AppText>
          </View>
        );
      }}
      renderItem={({ item }) =>
        item.kind === "team"
          ? <TeamRow deviceId={deviceId} team={item.team} />
          : <WorkspaceRow deviceId={deviceId} workspace={item.workspace} onActions={actions.open} />}
      ListFooterComponent={<>{actions.sheet}</>}
      ListEmptyComponent={
        filtered ? (
          <EmptyState title={t("machines.directory.no-matching-title", "No matching workspaces")} message={t("machines.directory.no-matching-message", "Try other words, or show all workspaces.")} />
        ) : (
          <EmptyState
            title={t("machines.directory.empty-title", "No workspaces shared yet")}
            message={t("machines.directory.empty-message", "Workspaces on this desktop appear here, grouped by project, as soon as it shares them.")}
          />
        )
      }
    />
  );
}

const styles = StyleSheet.create({
  list: { flex: 1, minHeight: 0 },
  content: { paddingHorizontal: spacing.md, paddingBottom: spacing.xl },
  top: { gap: spacing.sm, paddingTop: spacing.sm, paddingBottom: spacing.xs },
  sectionHeader: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    gap: spacing.sm,
    paddingTop: spacing.md,
    paddingBottom: spacing.xs,
  },
  sectionName: { flexDirection: "row", alignItems: "center", gap: 6, flexShrink: 1 },
  sectionTitle: { fontWeight: "600", flexShrink: 1, textTransform: "uppercase", letterSpacing: 0.4 },
  marks: { flexDirection: "row", alignItems: "center" },
  mark: { width: 24, height: 24, borderRadius: 12, borderWidth: 1.5, alignItems: "center", justifyContent: "center" },
  more: { marginLeft: 4 },
});
