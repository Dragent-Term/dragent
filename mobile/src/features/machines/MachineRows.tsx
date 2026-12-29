import { ResourceRow as MachineRowShell, countLabel } from "../../components/ResourceRow";
import type { ReactNode } from "react";
import { useLingui } from "@lingui/react";
import {
  AgentMark,
  BrowserMark,
  StatusBadge,
  TerminalMark,
  agentStateLabel,
  type AgentDotState,
} from "../../components";
import type { MachineSummary, RelayTab } from "../../transport/relayCatalog";
import { shownAgent } from "../../transport/relayCatalog";
import {
  countNeeds,
  mostUrgent,
  statusDot,
  type Need,
  type NeedCounts,
} from "../../machines/attention";

type TFn = (id: string, message: string, values?: Record<string, string | number>) => string;

/** Localized `needLabel` (machines/attention carries the English-only original). */
export function needLabelLocalized(t: TFn, need: Need, counts: NeedCounts): string {
  if (need === "needs_input") return t("machines.attention.needs-input", "{count, plural, one {# needs input} other {# need input}}", { count: counts.needsInput });
  if (need === "failed") return t("machines.attention.failed", "{count} failed", { count: counts.failed });
  return t("machines.attention.to-review", "{count} to review", { count: counts.review });
}

/** Localized `needsSummary`. */
export function needsSummaryLocalized(t: TFn, counts: NeedCounts): string | null {
  const parts = (["needs_input", "failed", "review"] as const)
    .filter((need) => (need === "needs_input" ? counts.needsInput : need === "failed" ? counts.failed : counts.review) > 0)
    .map((need) => needLabelLocalized(t, need, counts));
  return parts.length > 0 ? parts.join(" · ") : null;
}

export { ResourceRow as MachineRowShell, countLabel } from "../../components/ResourceRow";

function lastSeenLabel(t: TFn, lastSeenAt: number): string {
  const age = Date.now() - lastSeenAt;
  if (!Number.isFinite(age) || age < 0) return t("machines.rows.seen-just-now", "seen just now");
  if (age < 60_000) return t("machines.rows.seen-just-now", "seen just now");
  const minutes = Math.floor(age / 60_000);
  if (minutes < 60) return t("machines.rows.last-seen-minutes", "last seen {count}m ago", { count: minutes });
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return t("machines.rows.last-seen-hours", "last seen {count}h ago", { count: hours });
  return t("machines.rows.last-seen-days", "last seen {count}d ago", { count: Math.floor(hours / 24) });
}

/** §6.3: a same-account desktop this phone has no pin for. No name, no catalog. */
export function PairDesktopRow({ onPair }: { onPair: () => void }) {
  const { i18n } = useLingui();
  const t = (id: string, message: string, values?: Record<string, string | number>): string =>
    values === undefined ? i18n._({ id, message }) : i18n._({ id, message, values });
  return (
    <MachineRowShell
      icon="monitor"
      dot="idle"
      title={t("machines.rows.pair-title", "Pair this desktop to open it")}
      detail={t("machines.rows.pair-detail", "Same-account desktop · not paired on this phone")}
      accessibilityLabel={t("machines.rows.pair-accessibility", "Pair this desktop to open it, same-account desktop, not paired on this phone")}
      onPress={onPair}
      fullBleed
    />
  );
}

/** One live machine from account discovery. */
export function MachineRow({
  machine,
  needs,
  onOpen,
}: {
  machine: MachineSummary;
  /** What its agents wait for, from its live catalog; omitted until known. */
  needs?: NeedCounts | undefined;
  onOpen: (deviceId: string) => void;
}) {
  const { i18n } = useLingui();
  const t = (id: string, message: string, values?: Record<string, string | number>): string =>
    values === undefined ? i18n._({ id, message }) : i18n._({ id, message, values });
  const urgent = machine.online && needs ? mostUrgent(needs) : null;
  const summary = machine.online && needs ? needsSummaryLocalized(t, needs) : null;
  // Online and offline both say so under the name, mirroring each other.
  const detail = machine.online
    ? t("machines.rows.online-platform", "Online · {platform}", { platform: machine.platform })
    : t("machines.rows.offline-platform", "Offline · {platform} · {lastSeen}", { platform: machine.platform, lastSeen: lastSeenLabel(t, machine.last_seen_at) });
  return (
    <MachineRowShell
      icon="monitor"
      dot={machine.online ? "online" : "idle"}
      title={machine.name}
      detail={machine.version ? t("machines.rows.detail-version", "{detail} · v{version}", { detail, version: machine.version }) : detail}
      accessibilityLabel={t("machines.rows.machine-accessibility", "{name}, {state}, {platform}{summary}", { name: machine.name, state: machine.online ? t("machines.rows.online", "online") : t("machines.rows.offline", "offline"), platform: machine.platform, summary: summary ? t("machines.rows.machine-accessibility-summary", ", {summary}", { summary }) : "" })}
      onPress={() => onOpen(machine.device_id)}
      fullBleed
      trailing={
        urgent && needs ? (
          <StatusBadge
            label={needLabelLocalized(t, urgent, needs)}
            tone={urgent === "review" ? "success" : "danger"}
            accessibilityLabel={summary ?? needLabelLocalized(t, urgent, needs)}
          />
        ) : undefined
      }
    />
  );
}

/** One live project with its explicit workspace/tab counts. */
export function LiveProjectRow({
  name,
  workspaceCount,
  tabCount,
  needs,
  onOpen,
}: {
  name: string;
  workspaceCount: number;
  tabCount: number;
  needs?: NeedCounts | undefined;
  onOpen: () => void;
}) {
  const { i18n } = useLingui();
  const t = (id: string, message: string, values?: Record<string, string | number>): string =>
    values === undefined ? i18n._({ id, message }) : i18n._({ id, message, values });
  const summary = needs ? needsSummaryLocalized(t, needs) : null;
  const detail =
    t("machines.rows.project-detail", "{workspaces} · {tabs}", { workspaces: t("machines.rows.workspace-count", "{count, plural, one {# workspace} other {# workspaces}}", { count: workspaceCount }), tabs: t("machines.rows.open-tab-count", "{count, plural, one {# open tab} other {# open tabs}}", { count: tabCount }) });
  return (
    <MachineRowShell
      icon="folder"
      dot={needs ? statusDot(needs) : null}
      title={name}
      detail={detail}
      accessibilityLabel={t("machines.rows.project-accessibility", "{name}, {summary}{detail}", { name, summary: summary ? t("machines.rows.comma-summary", "{summary}, ", { summary }) : "", detail })}
      onPress={onOpen}
    />
  );
}

/** One live workspace: its own name and branch plus explicit tab count. */
export function LiveWorkspaceRow({
  name,
  branch,
  tabCount,
  needs,
  onOpen,
}: {
  name: string;
  branch: string;
  tabCount: number;
  needs?: NeedCounts | undefined;
  onOpen: () => void;
}) {
  const { i18n } = useLingui();
  const t = (id: string, message: string, values?: Record<string, string | number>): string =>
    values === undefined ? i18n._({ id, message }) : i18n._({ id, message, values });
  const summary = needs ? needsSummaryLocalized(t, needs) : null;
  const detail = t("machines.rows.workspace-detail", "{branch} · {tabs}", { branch, tabs: t("machines.rows.open-tab-count", "{count, plural, one {# open tab} other {# open tabs}}", { count: tabCount }) });
  return (
    <MachineRowShell
      icon="branch"
      dot={needs ? statusDot(needs) : null}
      title={name}
      detail={detail}
      accessibilityLabel={t("machines.rows.workspace-accessibility", "{name}, branch {branch}, {summary}{detail}", { name, branch, summary: summary ? t("machines.rows.comma-summary", "{summary}, ", { summary }) : "", detail })}
      onPress={onOpen}
    />
  );
}

function liveAgentDot(tab: RelayTab): AgentDotState {
  return statusDot(countNeeds([tab])) ?? "idle";
}

function liveTabKindLabel(t: TFn, tab: RelayTab): string {
  const agent = shownAgent(tab);
  if (tab.kind === "agent") return agent ? t("machines.rows.agent-kind-tab", "{agent} tab", { agent }) : t("machines.rows.agent-tab", "Agent tab");
  if (tab.kind === "terminal") return tab.agent_kind ? t("machines.rows.terminal-kind", "Terminal · {agent}", { agent: tab.agent_kind }) : t("machines.rows.terminal-tab", "Terminal tab");
  if (tab.kind === "browser") return t("machines.rows.browser-tab", "Browser tab");
  return t("machines.rows.settings-tab", "Settings tab");
}

function liveTabMark(tab: RelayTab): ReactNode {
  const agent = (shownAgent(tab) ?? "").trim().toLowerCase();
  if (tab.kind === "agent" || (tab.kind === "terminal" && agent !== "")) {
    if (agent !== "") {
      return <AgentMark agent={agent} size={22} />;
    }
  }
  if (tab.kind === "terminal" || tab.kind === "agent") return <TerminalMark size={22} />;
  if (tab.kind === "browser") return <BrowserMark size={20} />;
  return undefined;
}

/** One live tab: real kind, explicit agent identity/state, owning context. */
export function LiveTabRow({
  tab,
  context,
  onOpen,
}: {
  tab: RelayTab;
  context: string;
  onOpen: () => void;
}) {
  const { i18n } = useLingui();
  const t = (id: string, message: string, values?: Record<string, string | number>): string =>
    values === undefined ? i18n._({ id, message }) : i18n._({ id, message, values });
  const dot = liveAgentDot(tab);
  const kindLabel = liveTabKindLabel(t, tab);
  const live = dot !== "idle" ? agentStateLabel(dot) : null;
  const detail = t("machines.rows.tab-detail", "{context} · {kind}{live}", { context, kind: kindLabel, live: live ? t("machines.rows.tab-detail-live", " · {live}", { live }) : "" });
  const mark = liveTabMark(tab);
  return (
    <MachineRowShell
      icon="terminal"
      iconNode={mark}
      dot={dot}
      title={tab.title || kindLabel}
      detail={detail}
      accessibilityLabel={t("machines.rows.tab-accessibility", "{kind}: {title}, {detail}", { kind: kindLabel, title: tab.title || kindLabel, detail })}
      onPress={onOpen}
    />
  );
}

