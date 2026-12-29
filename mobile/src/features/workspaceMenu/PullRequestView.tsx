import { useCallback, useEffect, useRef, useState } from "react";
import { ActivityIndicator, Linking, RefreshControl, ScrollView, StyleSheet, View } from "react-native";
import { useLingui } from "@lingui/react";
import type { I18n } from "@lingui/core";
import { AppText, Button, Control, EmptyState, Icon, StatusBadge, type IconName } from "../../components";
import { useTheme } from "../../theme";
import { radii, spacing } from "../../theme/tokens";
import type { RelayRpcClient } from "../../transport/relayRpcClient";
import { countChecks, readiness, sortChecks, type CheckState, type PullRequestCheck, type PullRequestReading, type PullRequestStatus } from "../../pullRequests/model";
import { readPullRequestStatus } from "../../pullRequests/rpc";

/** Translated word for one check's state. */
export function checkStateLabel(i18n: I18n, state: CheckState): string {
  switch (state) {
    case "failed": return i18n._({ id: "workspace.pr.check-failed", message: "Failed" });
    case "running": return i18n._({ id: "workspace.pr.check-running", message: "Running" });
    case "pending": return i18n._({ id: "workspace.pr.check-pending", message: "Waiting" });
    case "passed": return i18n._({ id: "workspace.pr.check-passed", message: "Passed" });
    case "cancelled": return i18n._({ id: "workspace.pr.check-cancelled", message: "Cancelled" });
    case "skipped": return i18n._({ id: "workspace.pr.check-skipped", message: "Skipped" });
    case "neutral": return i18n._({ id: "workspace.pr.check-neutral", message: "Done" });
  }
}

/**
 * readiness()'s standing line, translated (same order and English;
 * tone still comes from readiness() in ../../pullRequests/model).
 */
function standingLabel(i18n: I18n, pr: PullRequestStatus): string {
  if (pr.state === "merged") return i18n._({ id: "workspace.pr.standing-merged", message: "Merged" });
  if (pr.state === "closed") return i18n._({ id: "workspace.pr.standing-closed", message: "Closed" });
  const counts = countChecks(pr.checks);
  if (pr.mergeable === "conflicting") return i18n._({ id: "workspace.pr.standing-conflicts", message: "Conflicts with the base branch" });
  if (counts.failed) return i18n._({ id: "workspace.pr.standing-checks-failing", message: "{count, plural, one {# check failing} other {# checks failing}}", values: { count: counts.failed } });
  if (counts.running || counts.pending) return i18n._({ id: "workspace.pr.standing-checks-running", message: "Checks running" });
  if (pr.review === "changes_requested") return i18n._({ id: "workspace.pr.standing-changes-requested", message: "Changes requested" });
  if (pr.draft) return i18n._({ id: "workspace.pr.draft", message: "Draft" });
  if (pr.review === "review_required") return i18n._({ id: "workspace.pr.standing-waiting-review", message: "Waiting for review" });
  return i18n._({ id: "workspace.pr.standing-ready", message: "Ready to merge" });
}
const ICON: Record<CheckState, IconName> = {
  failed: "close", running: "refresh", pending: "clock", passed: "check", cancelled: "minus", skipped: "minus", neutral: "minus",
};
const TONE: Record<CheckState, "danger" | "warning" | "success" | "textSubtle"> = {
  failed: "danger", running: "warning", pending: "warning", passed: "success", cancelled: "textSubtle", skipped: "textSubtle", neutral: "textSubtle",
};

/**
 * The workspace branch's pull request on GitHub: where it stands (checks,
 * conflicts, review), and every check with its result, each opening its
 * page. Read through the desktop's GitHub CLI; pull down to check again.
 */
export function PullRequestView({ rpc, root, onCreate }: { rpc: RelayRpcClient; root: string; onCreate: () => void }) {
  const { theme } = useTheme();
  const { i18n } = useLingui();
  const [reading, setReading] = useState<PullRequestReading | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const request = useRef(0);

  const load = useCallback(
    (pulled: boolean) => {
      const id = ++request.current;
      if (pulled) setRefreshing(true);
      readPullRequestStatus(rpc, root)
        .then((next) => {
          if (request.current !== id) return;
          setReading(next);
          setError(null);
        })
        .catch(() => request.current === id && setError(i18n._({ id: "workspace.pr.read-error", message: "The desktop couldn't read this branch's pull request. Pull down to try again." })))
        .finally(() => request.current === id && setRefreshing(false));
    },
    [rpc, root, i18n],
  );
  useEffect(() => load(false), [load]);

  const open = (url: string | null) => {
    if (url) void Linking.openURL(url).catch(() => {});
  };

  const refresh = <RefreshControl refreshing={refreshing} onRefresh={() => load(true)} tintColor={theme.colors.textMuted} />;
  if (reading === null) {
    return error ? (
      <ScrollView refreshControl={refresh} contentContainerStyle={styles.pad}>
        <EmptyState title={i18n._({ id: "workspace.pr.cant-read-title", message: "Couldn't read the pull request" })} message={error} />
      </ScrollView>
    ) : (
      <ActivityIndicator style={styles.pad} color={theme.colors.accent} />
    );
  }
  if (reading.pr === null) {
    return (
      <ScrollView refreshControl={refresh} contentContainerStyle={styles.pad}>
        <EmptyState title={i18n._({ id: "workspace.pr.no-pr-title", message: "No pull request" })} message={reading.reason} actionLabel={i18n._({ id: "workspace.pr.create-pr", message: "Create pull request" })} onAction={onCreate} />
      </ScrollView>
    );
  }
  const pr = reading.pr;
  const standing = readiness(pr);
  const counts = countChecks(pr.checks);
  return (
    <ScrollView refreshControl={refresh} contentContainerStyle={styles.content}>
      <View style={[styles.card, { backgroundColor: theme.colors.surface, borderColor: theme.colors.border }]}>
        <View style={styles.row}>
          <Icon name="pull-request" size={18} tone="accent" />
          <AppText variant="caption" tone="textMuted">{i18n._({ id: "workspace.pr.header", message: "#{number} · {head} → {base}", values: { number: pr.number, head: pr.head, base: pr.base } })}</AppText>
        </View>
        <AppText style={styles.title} selectable>{pr.title}</AppText>
        <View style={styles.badges}>
          <StatusBadge label={standingLabel(i18n, pr)} tone={standing.tone} />
          {pr.draft ? <StatusBadge label={i18n._({ id: "workspace.pr.draft", message: "Draft" })} /> : null}
          {pr.review === "approved" ? <StatusBadge label={i18n._({ id: "workspace.pr.approved", message: "Approved" })} tone="success" /> : null}
        </View>
        {pr.url ? <Button label={i18n._({ id: "workspace.pr.open-github", message: "Open on GitHub" })} size="sm" variant="ghost" leading={<Icon name="arrow-up-right" size={14} />} onPress={() => open(pr.url)} /> : null}
      </View>
      <View style={styles.headingRow}>
        <AppText variant="caption" tone="textMuted" style={styles.heading}>{i18n._({ id: "workspace.pr.checks-heading", message: "CHECKS · {count}", values: { count: pr.checks.length } })}</AppText>
        <View style={styles.badges}>
          {(["failed", "running", "pending", "passed"] as const).map((state) =>
            counts[state] ? <StatusBadge key={state} label={i18n._({ id: "workspace.pr.check-count", message: "{count} {state}", values: { count: counts[state], state: checkStateLabel(i18n, state).toLowerCase() } })} tone={state === "passed" ? "success" : state === "failed" ? "danger" : "warning"} /> : null,
          )}
        </View>
      </View>
      {pr.checks.length === 0 ? (
        <EmptyState title={i18n._({ id: "workspace.pr.no-checks-title", message: "No checks" })} message={i18n._({ id: "workspace.pr.no-checks-message", message: "No checks have reported on this pull request's latest commit." })} />
      ) : (
        sortChecks(pr.checks).map((check, index) => <CheckRow key={`${check.name}:${index}`} check={check} onOpen={() => open(check.url)} />)
      )}
    </ScrollView>
  );
}

function CheckRow({ check, onOpen }: { check: PullRequestCheck; onOpen: () => void }) {
  const { theme } = useTheme();
  const { i18n } = useLingui();
  return (
    <Control
      accessibilityRole={check.url ? "link" : "text"}
      accessibilityLabel={i18n._({ id: "workspace.pr.check-label", message: "{name}: {state}", values: { name: check.name, state: checkStateLabel(i18n, check.state) } })}
      disabled={!check.url}
      onPress={onOpen}
      style={({ pressed }) => [styles.check, { borderColor: theme.colors.border, backgroundColor: pressed ? theme.colors.surfaceRaised : theme.colors.surface }]}
    >
      <Icon name={ICON[check.state]} size={16} tone={TONE[check.state]} />
      <View style={styles.grow}>
        <AppText numberOfLines={1}>{check.name}</AppText>
        {check.workflow ? <AppText variant="caption" tone="textSubtle" numberOfLines={1}>{check.workflow}</AppText> : null}
      </View>
      <AppText variant="caption" tone={TONE[check.state]}>{checkStateLabel(i18n, check.state)}</AppText>
      {check.url ? <Icon name="arrow-up-right" size={14} tone="textSubtle" /> : null}
    </Control>
  );
}

const styles = StyleSheet.create({
  pad: { padding: spacing.md },
  content: { padding: spacing.md, gap: spacing.sm, paddingBottom: spacing.xl },
  card: { borderWidth: 1, borderRadius: radii.lg, borderCurve: "continuous", padding: spacing.md, gap: spacing.sm },
  row: { flexDirection: "row", alignItems: "center", gap: spacing.xs },
  title: { fontSize: 17, lineHeight: 23, fontWeight: "600" },
  badges: { flexDirection: "row", flexWrap: "wrap", gap: spacing.xs },
  headingRow: { gap: spacing.xs, paddingTop: spacing.sm },
  heading: { letterSpacing: 0.6 },
  check: { flexDirection: "row", alignItems: "center", gap: spacing.sm, borderWidth: 1, borderRadius: radii.md, padding: spacing.sm, minHeight: 48 },
  grow: { flex: 1, minWidth: 0 },
});
