import { FlatList, StyleSheet, View } from "react-native";
import { useLingui } from "@lingui/react";
import { router, useLocalSearchParams } from "expo-router";
import { Button, EmptyState, IconButton, LoadingState, TabStrip, RefreshButton } from "../../components";
import { useTheme } from "../../theme";
import { MACHINE_VIEWS, parseMachineView } from "../../preview/machineNavigation";
import { useMachine } from "../../machines/MachineContext";
import { pairedDesktopName } from "../../transport/e2ee/native";
import {
  knownProjectKeys,
  orphanWorkspaces,
  projectKey,
  tabsForProject,
  tabsForWorkspace,
  workspaceKey,
  workspacesForProject,
} from "../../machines/machineCatalog";
import { machineNewSessionPath, machineProjectPath } from "../../machines/routes";
import { MachineHeader } from "./MachineHeader";
import { countNeeds } from "../../machines/attention";
import { Feedback } from "../shared/Feedback";
import { WorkspaceDirectory } from "./WorkspaceDirectory";
import { parseStatusFilter } from "../../machines/workspaceDirectory";
import { MachineCoordinationSection } from "./MachineCoordinationSection";
import { MachineTasksSection } from "./MachineTasksSection";
import { MachineUsageSection } from "./MachineUsageSection";
import { SecurityScreen } from "../security/SecurityScreen";
import { useSecurityState } from "../security/useSecurityState";
import { unpairDesktop } from "../../transport/e2ee/native";
import { machineWorkspacePath } from "../../machines/routes";

/** The desktop's live areas: every workspace (grouped by project), and agent coordination. */
const LIVE_MACHINE_VIEW_IDS = ["projects", "coordination", "tasks", "usage"] as const;

/**
 * Live machine: real projects from the catalog subscription plus readonly
 * live agent coordination. The five machine areas follow Dragent desktop;
 * automation, review and tasks honestly report unavailable with no fixture
 * presented as live.
 */
export function MachineScreen({ deviceId }: { deviceId: string }) {
  const { theme } = useTheme();
  const { i18n } = useLingui();
  const t = (id: string, message: string, values?: Record<string, string | number>): string =>
    values === undefined ? i18n._({ id, message }) : i18n._({ id, message, values });
  const machine = useMachine();
  const { view: rawView, show } = useLocalSearchParams<{ view?: string | string[]; show?: string | string[] }>();
  const rawId = Array.isArray(rawView) ? rawView[0] : rawView;
  // Usage is a live-only area (no sample version), so it isn't a preview view.
  const parsed: string = rawId === "usage" ? "usage" : parseMachineView(rawId);
  // Only areas that show live data are offered; others open the workspaces.
  const liveViews = [
    { id: "projects", label: t("machines.screen.view.workspaces", "Workspaces"), hint: t("machines.screen.view.workspaces-hint", "Every workspace on this desktop, grouped by project") },
    { id: "coordination", label: t("machines.screen.view.coordination", "Coordination"), hint: t("machines.screen.view.coordination-hint", "Agent coordination on this desktop") },
    { id: "tasks", label: t("machines.screen.view.tasks", "Tasks"), hint: t("machines.screen.view.tasks-hint", "Your organisation's tasks") },
    { id: "usage", label: t("machines.screen.view.usage", "Usage"), hint: t("machines.screen.view.usage-hint", "What the agents on this desktop used, and their plan limits") },
  ] as const;
  const view = LIVE_MACHINE_VIEW_IDS.some((entry) => entry === parsed) ? parsed : "projects";
  const { catalog } = machine;
  // The name from pairing first: the server knows no names after the E2EE
  // cut-over, and an id is never a useful title.
  const pairedName = pairedDesktopName(deviceId);
  const desktopName = pairedName || catalog.machine?.name || t("machines.screen.your-desktop", "your desktop");
  const security = useSecurityState({
    secure: machine.socket.secure ?? null,
    socketError: machine.socket.error,
    desktopName,
  });

  const header = (
    <MachineHeader
      title={
        catalog.status === "live"
          ? (catalog.catalog.machine?.name || pairedName || catalog.machine.name || t("machines.screen.desktop", "Desktop"))
          : (pairedName ?? t("machines.screen.desktop", "Desktop"))
      }
      subtitle={
        catalog.status === "live"
          ? [catalog.catalog.machine?.platform || catalog.machine.platform, catalog.catalog.machine?.version ?? catalog.machine.version]
              .filter(Boolean).map((part, i) => (i === 1 ? t("machines.screen.version-part", "v{version}", { version: String(part) }) : part)).join(" · ")
          : ""
      }
      online={catalog.status === "live" ? catalog.machine.online : null}
      onBack={() => router.navigate("/")}
      backLabel={t("machines.screen.back-home", "Back to home")}
      actions={
        catalog.status === "live" && !catalog.machine.online ? undefined : (
          <>
            <IconButton name="plus" label={t("machines.screen.new-session", "New agent session")} onPress={() => router.push(machineNewSessionPath(deviceId))} />
            <RefreshButton
              label={t("machines.screen.refresh", "Refresh this desktop")}
              onPress={machine.reconnect}
              refreshing={catalog.status === "loading"}
            />
          </>
        )
      }
    />
  );

  if (catalog.status === "loading") {
    return (
      <View style={[styles.frame, { backgroundColor: theme.colors.background }]}>
        {header}
        <LoadingState label={t("machines.screen.loading-catalog", "Loading this machine's live catalog…")} />
      </View>
    );
  }

  if (catalog.status === "unavailable") {
    if (security) {
      return (
        <View style={[styles.frame, { backgroundColor: theme.colors.background }]}>
          {header}
          <SecurityScreen
            state={security}
            desktopName={catalog.machine?.name || deviceId}
            onPairAgain={() => router.push("/pair-scan")}
            onRemoveDesktop={() => {
              void unpairDesktop(deviceId).then(() => router.replace("/"));
            }}
            onRetry={machine.reconnect}
          />
        </View>
      );
    }
    return (
      <View style={[styles.frame, { backgroundColor: theme.colors.background }]}>
        {header}
        <View style={styles.padded}>
          <Feedback message={catalog.reason} />
          <Button label={machine.socket.sessionStatus === "ended" ? t("machines.common.start-new-session", "Start new session") : t("machines.common.retry", "Retry")} size="sm" variant="ghost" onPress={machine.reconnect} />
        </View>
      </View>
    );
  }

  if (!catalog.machine.online) {
    return (
      <View style={[styles.frame, { backgroundColor: theme.colors.background }]}>
        {header}
        <EmptyState
          title={t("machines.common.offline-title", "This machine is offline")}
          message={t("machines.screen.offline-message", "Its live catalog resumes when the desktop reconnects. Controls stay disabled while offline.")}
          actionLabel={t("machines.common.retry", "Retry")}
          onAction={machine.reconnect}
        />
      </View>
    );
  }

  const projects = catalog.catalog.projects;
  const keys = knownProjectKeys(catalog.catalog);
  const orphans = orphanWorkspaces(catalog.catalog, keys);

  return (
    <View style={[styles.frame, { backgroundColor: theme.colors.background }]}>
      {header}
      <TabStrip
        label={t("machines.screen.sections-label", "Machine sections")}
        options={liveViews}
        value={view}
        onChange={(next) => router.setParams({ view: next })}
      />
      {view === "projects" ? (
        <WorkspaceDirectory
          key={`show:${parseStatusFilter(show)}`}
          deviceId={deviceId}
          catalog={catalog.catalog}
          initialStatus={parseStatusFilter(show)}
          header={catalog.warning ? <Feedback message={catalog.warning} /> : undefined}
        />
      ) : view === "coordination" ? (
        <MachineCoordinationSection deviceId={deviceId} />
      ) : view === "tasks" ? (
        <MachineTasksSection deviceId={deviceId} />
      ) : view === "usage" ? (
        <MachineUsageSection />
      ) : (
        <EmptyState
          title={t("machines.screen.unavailable-title", "{label} isn't available live yet", { label: MACHINE_VIEWS.find((entry) => entry.id === view)?.label ?? t("machines.screen.this-area", "This area") })}
          message={t("machines.screen.unavailable-message", "Only workspaces, agent coordination and tasks browse live data today. This area shows nothing rather than sample content.")}
        />
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  frame: { flex: 1, minHeight: 0 },
  list: { paddingBottom: 24 },
  padded: { gap: 12, padding: 16 },
  warning: { paddingHorizontal: 16, paddingTop: 12 },
  orphans: { paddingTop: 8 },
});
