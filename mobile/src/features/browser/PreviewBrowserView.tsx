import { useLingui } from "@lingui/react";
import { ScrollView, StyleSheet, View } from "react-native";
import { AppText, Button, Icon, IconButton, StatusBadge, TabStrip } from "../../components";
import type { BrowserPage, PreviewBrowserState } from "../../preview/types";
import { useTheme } from "../../theme";
import { spacing } from "../../theme/tokens";

interface PreviewBrowserViewProps {
  state: PreviewBrowserState;
  projectName: string;
  workspaceName: string;
  onNavigate: (page: BrowserPage) => void;
  onBack: () => void;
  onForward: () => void;
  onReload: () => void;
}

const PAGE_DEFS = [
  { id: "overview", messageId: "browser.preview.page.overview", message: "Overview" },
  { id: "activity", messageId: "browser.preview.page.activity", message: "Activity" },
  { id: "settings", messageId: "browser.preview.page.settings", message: "Settings" },
] as const;

function PageRow({ title, detail, status }: { title: string; detail: string; status?: string }) {
  const { theme } = useTheme();
  return (
    <View style={[styles.pageRow, { borderColor: theme.colors.border }]}>
      <View style={styles.rowCopy}>
        <AppText style={styles.rowTitle}>{title}</AppText>
        <AppText variant="caption" tone="textMuted">{detail}</AppText>
      </View>
      {status ? <StatusBadge label={status} tone="neutral" /> : null}
    </View>
  );
}

/**
 * An original local webpage preview. The tab owns its history; this renderer
 * has no networking or desktop-control behavior. A future browser transport
 * can supply a real desktop surface without changing workspace navigation.
 */
export function PreviewBrowserView({
  state, projectName, workspaceName, onNavigate, onBack, onForward, onReload,
}: PreviewBrowserViewProps) {
  const { theme } = useTheme();
  const { i18n } = useLingui();
  const pages: readonly { id: BrowserPage; label: string }[] = PAGE_DEFS.map((page) => ({
    id: page.id,
    label: i18n._({ id: page.messageId, message: page.message }),
  }));
  const address = `https://preview.example/${state.page}`;
  return (
    <View testID="preview-browser-view" style={[styles.frame, { backgroundColor: theme.colors.background }]}>
      <View style={[styles.chrome, { backgroundColor: theme.colors.surface, borderColor: theme.colors.border }]}>
        <IconButton name="arrow-left" label={i18n._({ id: "browser.preview.back", message: "Browser back" })} disabled={state.index === 0} onPress={onBack} />
        <IconButton name="arrow-right" label={i18n._({ id: "browser.preview.forward", message: "Browser forward" })} disabled={state.index >= state.history.length - 1} onPress={onForward} />
        <View accessible accessibilityRole="text" accessibilityLabel={i18n._({ id: "browser.preview.address-label", message: "Browser address: {address}", values: { address } })}
          testID="preview-browser-address" style={[styles.address, { backgroundColor: theme.colors.surfaceRaised, borderColor: theme.colors.border }]}>
          <Icon name="browser" size={14} />
          <AppText variant="caption" tone="textMuted" numberOfLines={1} selectable style={styles.addressText}>{address}</AppText>
        </View>
        <IconButton name="refresh" label={i18n._({ id: "browser.preview.reload", message: "Reload page" })} accessibilityHint={i18n._({ id: "browser.preview.reload-hint", message: "Refreshes this sample page." })} onPress={onReload} />
      </View>
      <ScrollView key={`${state.page}:${state.revision}`} style={styles.frame}
        contentContainerStyle={styles.viewport} keyboardShouldPersistTaps="handled">
        <View style={styles.page}>
          <View style={styles.pageHeading}>
            <AppText variant="title" accessibilityRole="header">{projectName}</AppText>
            <AppText variant="caption" tone="textMuted">{i18n._({ id: "browser.preview.workspace-sample", message: "{workspaceName} · Sample webpage", values: { workspaceName } })}</AppText>
          </View>
          <TabStrip label={i18n._({ id: "browser.preview.sections-label", message: "Preview page sections" })} options={pages} value={state.page} onChange={onNavigate} />
          {state.page === "overview" ? (
            <View style={styles.section}>
              <AppText variant="title" accessibilityRole="header">{i18n._({ id: "browser.preview.overview.title", message: "A clear view of the work" })}</AppText>
              <AppText tone="textMuted">{i18n._({ id: "browser.preview.overview.body", message: "An example project page running inside this workspace’s browser tab." })}</AppText>
              <PageRow title={i18n._({ id: "browser.preview.overview.navigation-title", message: "Navigation" })} detail={i18n._({ id: "browser.preview.overview.navigation-detail", message: "Keep the route from a project to its workspace easy to follow." })} status={i18n._({ id: "browser.preview.status.ready", message: "Ready" })} />
              <PageRow title={i18n._({ id: "browser.preview.overview.workspace-title", message: "Workspace context" })} detail={i18n._({ id: "browser.preview.overview.workspace-detail", message: "Give every workspace its own branch and open tabs." })} status={i18n._({ id: "browser.preview.status.in-review", message: "In review" })} />
              <PageRow title={i18n._({ id: "browser.preview.overview.sessions-title", message: "Independent sessions" })} detail={i18n._({ id: "browser.preview.overview.sessions-detail", message: "Keep terminal, agent and browser state with the tab that owns it." })} status={i18n._({ id: "browser.preview.status.ready", message: "Ready" })} />
              <View style={styles.actions}>
                <Button label={i18n._({ id: "browser.preview.overview.view-activity", message: "View activity" })} onPress={() => onNavigate("activity")} />
                <Button label={i18n._({ id: "browser.preview.overview.project-settings", message: "Project settings" })} variant="ghost" onPress={() => onNavigate("settings")} />
              </View>
            </View>
          ) : state.page === "activity" ? (
            <View style={styles.section}>
              <AppText variant="title" accessibilityRole="header">{i18n._({ id: "browser.preview.activity.title", message: "Project activity" })}</AppText>
              <AppText tone="textMuted">{i18n._({ id: "browser.preview.activity.body", message: "Sample activity for this workspace." })}</AppText>
              <PageRow title={i18n._({ id: "browser.preview.activity.layout-title", message: "Review the workspace layout" })} detail={i18n._({ id: "browser.preview.activity.layout-detail", message: "Check that the branch and open tabs are visible in context." })} />
              <PageRow title={i18n._({ id: "browser.preview.activity.second-tab-title", message: "Try a second tab" })} detail={i18n._({ id: "browser.preview.activity.second-tab-detail", message: "Browser history, agent messages and shell output stay separate." })} />
              <PageRow title={i18n._({ id: "browser.preview.activity.small-screen-title", message: "Check the small screen" })} detail={i18n._({ id: "browser.preview.activity.small-screen-detail", message: "Keep primary controls reachable while the content scrolls." })} />
              <Button label={i18n._({ id: "browser.preview.activity.back-overview", message: "Back to overview" })} variant="ghost" onPress={() => onNavigate("overview")} />
            </View>
          ) : (
            <View style={styles.section}>
              <AppText variant="title" accessibilityRole="header">{i18n._({ id: "browser.preview.settings.title", message: "Project settings" })}</AppText>
              <PageRow title={i18n._({ id: "browser.preview.settings.project-title", message: "Project" })} detail={projectName} />
              <PageRow title={i18n._({ id: "browser.preview.settings.workspace-title", message: "Workspace" })} detail={workspaceName} />
              <PageRow title={i18n._({ id: "browser.preview.settings.appearance-title", message: "Appearance" })} detail={i18n._({ id: "browser.preview.settings.appearance-detail", message: "{themeName} · follows the app theme", values: { themeName: theme.name } })} />
              <PageRow title={i18n._({ id: "browser.preview.settings.environment-title", message: "Environment" })} detail={i18n._({ id: "browser.preview.settings.environment-detail", message: "Local preview" })} />
              <Button label={i18n._({ id: "browser.preview.settings.view-overview", message: "View overview" })} variant="ghost" onPress={() => onNavigate("overview")} />
            </View>
          )}
        </View>
      </ScrollView>
    </View>
  );
}

const styles = StyleSheet.create({
  frame: { flex: 1, minHeight: 0 },
  chrome: { flexDirection: "row", alignItems: "center", gap: 2, padding: 4, borderBottomWidth: 1 },
  address: { flex: 1, minWidth: 0, minHeight: 36, flexDirection: "row", alignItems: "center", gap: 6, borderWidth: 1, borderRadius: 6, paddingHorizontal: 8 },
  addressText: { flex: 1, minWidth: 0 },
  viewport: { flexGrow: 1, alignItems: "center", padding: spacing.lg },
  page: { width: "100%", maxWidth: 920, gap: spacing.lg },
  pageHeading: { gap: spacing.xs },
  section: { gap: spacing.md },
  pageRow: { flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: spacing.sm, borderBottomWidth: 1, paddingVertical: spacing.md },
  rowCopy: { flexGrow: 1, flexShrink: 1, flexBasis: 220, minWidth: 0, gap: spacing.xs },
  rowTitle: { fontWeight: "600" },
  actions: { flexDirection: "row", flexWrap: "wrap", gap: spacing.sm },
});
