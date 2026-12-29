import { useLingui } from "@lingui/react";
import { useCallback, useEffect, useMemo, useReducer, useState } from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { AppText, Button, FormField, Icon, IconButton, SegmentedControl, StatusBadge } from "../../components";
import { FieldInput } from "../../components/FieldInput";
import { useTheme } from "../../theme";
import { useAsyncAction } from "../../hooks/useAsyncAction";
import { spacing } from "../../theme/tokens";
import { Feedback } from "./Feedback";
import {
  TERMINAL_KEYSTROKES,
  canRecallNewer,
  canRecallOlder,
  canSendToSession,
  commandToSend,
  draftReducer,
  initialDrafts,
  isUsableCommand,
  isUsableKeystrokeText,
  keystrokesToSend,
  prepareAgentDraftLocalized,
  pushCommandHistory,
  sendBlockerReasonLocalized,
  stepCommandHistory,
  terminalKeystrokeHintLocalized,
  tooLargeMessageLocalized,
  type SessionWriters,
} from "./sessionInput";

export type SessionViewMode = "terminal" | "agent";
export type TerminalEntryMode = "command" | "input";

export interface SessionComposerProps {
  /** Saved-session id; drafts reset whenever it changes so text never leaks rooms. */
  sessionId: string;
  mode: SessionViewMode;
  connected: boolean;
  role: "viewer" | "controller" | null;
  /** Latest host agent status, if the host shared one. */
  aiStatus: string | null;
  /** Host reports a command currently running. */
  commandRunning: boolean;
  writers: SessionWriters | null;
  environment?: "live" | "preview";
  layout?: "form" | "dock";
  /** Offer only input operations supported by the attached transport. */
  terminalEntryModes?: readonly TerminalEntryMode[];
}

const TERMINAL_ENTRY_DEFS = [
  { id: "command", labelId: "shared.composer.entry.command", label: "Command", hintId: "shared.composer.entry.command-hint", hint: "Run a full command" },
  { id: "input", labelId: "shared.composer.entry.input", label: "Input", hintId: "shared.composer.entry.input-hint", hint: "Send keystrokes to the running terminal" },
] as const;

/**
 * Mode-specific composer for a live session. The screen keeps this mounted
 * for the whole session: when the role is not controller it renders nothing
 * but keeps drafts, so a transient disconnect or downgrade never discards
 * text. Every write is gated by a live controller connection; drafts survive
 * failures and clear on success or explicit cancel only.
 */
export function SessionComposer({
  sessionId, mode, connected, role, aiStatus, commandRunning, writers, environment = "live", layout = "form", terminalEntryModes,
}: SessionComposerProps) {
  const { i18n } = useLingui();
  const t = useCallback(
    (id: string, fallback: string, values?: Record<string, string | number>) => i18n._({ id, message: fallback, ...(values ? { values } : {}) }),
    [i18n],
  );
  const { theme } = useTheme();
  const insets = useSafeAreaInsets();
  const allEntryOptions = TERMINAL_ENTRY_DEFS.map((option) => ({
    id: option.id,
    label: i18n._({ id: option.labelId, message: option.label }),
    hint: i18n._({ id: option.hintId, message: option.hint }),
  }));
  const entryOptions = terminalEntryModes ? allEntryOptions.filter((option) => terminalEntryModes.includes(option.id)) : allEntryOptions;
  const firstEntry = entryOptions[0]?.id ?? "input";
  const writable = writers !== null && (mode === "agent" || entryOptions.length > 0) && canSendToSession({ status: connected ? "connected" : "idle", role });
  const [drafts, dispatchDrafts] = useReducer(draftReducer, sessionId, initialDrafts);
  const [selectedEntry, setEntry] = useState<TerminalEntryMode>(firstEntry);
  const entry = entryOptions.some((option) => option.id === selectedEntry) ? selectedEntry : firstEntry;
  const [keyError, setKeyError] = useState<string | null>(null);
  const [keysVisible, setKeysVisible] = useState(false);
  // Per-session command history (oldest → newest). Reset on session switch
  // so commands never leak rooms; survives disconnects and role flaps.
  const [commandHistory, setCommandHistory] = useState<string[]>([]);
  const [historyIndex, setHistoryIndex] = useState<number | null>(null);
  const [stashedCommand, setStashedCommand] = useState("");
  const question = useMemo(() => prepareAgentDraftLocalized(drafts.query, t), [drafts.query, t]);

  useEffect(() => {
    dispatchDrafts({ type: "session", sessionId });
    setEntry(firstEntry);
    setKeyError(null);
    setKeysVisible(false);
    setCommandHistory([]);
    setHistoryIndex(null);
    setStashedCommand("");
  }, [sessionId, firstEntry]);

  const exitHistoryBrowse = () => {
    setHistoryIndex(null);
  };

  const editCommand = (value: string) => {
    // Manual edits supersede browsing: the new text is the draft.
    if (historyIndex !== null) setHistoryIndex(null);
    dispatchDrafts({ type: "edit", field: "command", value });
  };

  const recallOlder = () => {
    if (commandHistory.length === 0) return;
    const draftForRecall = historyIndex === null ? drafts.command : stashedCommand;
    if (historyIndex === null) setStashedCommand(drafts.command);
    const step = stepCommandHistory(commandHistory, historyIndex, "older", draftForRecall);
    setHistoryIndex(step.index);
    dispatchDrafts({ type: "edit", field: "command", value: step.value });
  };

  const recallNewer = () => {
    if (historyIndex === null) return;
    const step = stepCommandHistory(commandHistory, historyIndex, "newer", stashedCommand);
    setHistoryIndex(step.index);
    dispatchDrafts({ type: "edit", field: "command", value: step.value });
  };

  const clearCommand = () => {
    exitHistoryBrowse();
    dispatchDrafts({ type: "cancel", field: "command" });
  };

  const clearKeystrokes = () => {
    dispatchDrafts({ type: "cancel", field: "keystrokes" });
  };

  const clearQuery = () => {
    dispatchDrafts({ type: "cancel", field: "query" });
  };

  const runCommand = useAsyncAction(async () => {
    if (!isUsableCommand(drafts.command)) throw new Error(t("shared.composer.command.empty", "Type a command to run first."));
    const payload = commandToSend(drafts.command);
    if (payload === null) throw new Error(tooLargeMessageLocalized(t));
    if (!writers?.executeCommand(payload)) {
      throw new Error(t("shared.composer.command.not-sent", "This command was not sent. Connect with Edit access and try again."));
    }
    // History only records text the transport accepted; browsing resets.
    setCommandHistory((previous) => pushCommandHistory(previous, payload));
    setHistoryIndex(null);
    setStashedCommand("");
    dispatchDrafts({ type: "sent", field: "command" });
  });

  const sendKeys = useAsyncAction(async () => {
    if (!isUsableKeystrokeText(drafts.keystrokes)) throw new Error(t("shared.composer.keystrokes.empty", "Type something to send first."));
    const payload = keystrokesToSend(drafts.keystrokes);
    if (payload === null) throw new Error(tooLargeMessageLocalized(t));
    if (!writers?.sendInput(payload)) {
      throw new Error(t("shared.composer.keystrokes.not-sent", "These keystrokes were not sent. Connect with Edit access and try again."));
    }
    dispatchDrafts({ type: "sent", field: "keystrokes" });
  });

  const askAgent = useAsyncAction(async () => {
    if (!question.ok) throw new Error(question.message);
    if (!writers?.sendAgentQuery(question.text)) {
      throw new Error(t("shared.composer.question.not-sent", "This question was not sent. Connect with Edit access and try again."));
    }
    dispatchDrafts({ type: "sent", field: "query" });
  });

  const stopAgentAction = useAsyncAction(async () => {
    if (!writers?.stopAgent()) {
      throw new Error(t("shared.composer.stop.not-sent", "The stop request was not sent. Connect with Edit access and try again."));
    }
  });

  const sendKey = (bytes: string, label: string) => {
    if (!writers) {
      setKeyError(t("shared.composer.key.not-ready", "The session is not ready yet. Try again in a moment."));
      return;
    }
    const blocker = !writable ? sendBlockerReasonLocalized({ status: connected ? "connected" : "idle", role }, t) : null;
    if (blocker) {
      setKeyError(blocker);
      return;
    }
    const sent = writers.sendInput(bytes);
    setKeyError(sent ? null : t("shared.composer.key.not-sent", "That key ({label}) was not sent. Connect with Edit access and try again.", { label }));
  };

  if (role !== "controller") return null;

  const olderDisabled = !canRecallOlder(commandHistory, historyIndex);
  const newerDisabled = !canRecallNewer(commandHistory, historyIndex);
  const historyPosition = commandHistory.length === 0
    ? i18n._({ id: "shared.composer.history.empty", message: "No history yet" })
    : historyIndex === null
      ? i18n._({ id: "shared.composer.history.count", message: "{count, plural, one {# command} other {# commands}}", values: { count: commandHistory.length } })
      : i18n._({ id: "shared.composer.history.position", message: "{current} of {total}", values: { current: historyIndex + 1, total: commandHistory.length } });

  const historyAccessory = (variant: "dock" | "form") => (
    <View
      accessibilityRole="toolbar"
      accessibilityLabel={i18n._({ id: "shared.composer.history.label", message: "Command history" })}
      style={variant === "dock" ? styles.historyBarDock : styles.historyBar}
    >
      <ScrollView
        horizontal
        keyboardShouldPersistTaps="handled"
        showsHorizontalScrollIndicator={false}
        style={styles.historyScroll}
        contentContainerStyle={styles.historyContent}
      >
        <Button
          label="↑"
          accessibilityLabel={i18n._({ id: "shared.composer.history.older-label", message: "Recall older command" })}
          accessibilityHint={i18n._({ id: "shared.composer.history.older-hint", message: "Replaces the command draft with the previous sent command" })}
          size="sm"
          variant="ghost"
          disabled={olderDisabled}
          onPress={recallOlder}
          style={styles.historyButton}
        />
        <Button
          label="↓"
          accessibilityLabel={i18n._({ id: "shared.composer.history.newer-label", message: "Recall newer command" })}
          accessibilityHint={i18n._({ id: "shared.composer.history.newer-hint", message: "Moves forward through sent commands, restoring your draft at the end" })}
          size="sm"
          variant="ghost"
          disabled={newerDisabled}
          onPress={recallNewer}
          style={styles.historyButton}
        />
        <Button
          label={i18n._({ id: "shared.composer.clear", message: "Clear" })}
          accessibilityLabel={i18n._({ id: "shared.composer.history.clear-label", message: "Clear command draft" })}
          accessibilityHint={i18n._({ id: "shared.composer.history.clear-hint", message: "Discards the command draft without sending" })}
          size="sm"
          variant="ghost"
          disabled={drafts.command.length === 0}
          onPress={clearCommand}
          style={styles.historyButton}
        />
        <AppText variant="caption" tone="textMuted" style={styles.historyPosition}>
          {historyPosition}
        </AppText>
      </ScrollView>
    </View>
  );

  const keysAccessory = (
    <ScrollView
      horizontal
      keyboardShouldPersistTaps="handled"
      accessibilityRole="toolbar"
      accessibilityLabel={i18n._({ id: "shared.composer.keys.label", message: "Terminal keys" })}
      style={styles.keysScroll}
      contentContainerStyle={styles.keysContent}
    >
      {TERMINAL_KEYSTROKES.map((key) => (
        <Button
          key={key.id}
          label={key.label}
          size="sm"
          variant="ghost"
          accessibilityLabel={terminalKeystrokeHintLocalized(key.id, t)}
          disabled={!writable}
          onPress={() => sendKey(key.bytes, key.label)}
          style={styles.keyButton}
        />
      ))}
    </ScrollView>
  );

  if (layout === "dock") {
    const agent = mode === "agent";
    const input = !agent && entry === "input";
    const field = agent ? "query" : input ? "keystrokes" : "command";
    const action = agent ? askAgent : input ? sendKeys : runCommand;
    const valid = agent ? question.ok : input ? isUsableKeystrokeText(drafts.keystrokes) : isUsableCommand(drafts.command);
    return (
      <View style={[styles.dock, { backgroundColor: theme.colors.surface, borderColor: theme.colors.border, paddingBottom: 6 + insets.bottom }]}>
        {!agent && entry === "command" ? historyAccessory("dock") : null}
        {!agent && keysVisible ? (
          <View style={styles.section}>
            {entryOptions.length > 1 ? <SegmentedControl label={i18n._({ id: "shared.composer.entry-mode", message: "Terminal input mode" })} layout="scroll" options={entryOptions} value={entry} onChange={(next) => { setEntry(next); setHistoryIndex(null); }} /> : null}
            {keysAccessory}
          </View>
        ) : null}
        <View style={styles.dockRow}>
          {!agent ? <IconButton name="keyboard" label={keysVisible ? i18n._({ id: "shared.composer.keys.hide", message: "Hide terminal keys" }) : i18n._({ id: "shared.composer.keys.show", message: "Show terminal keys" })}
            accessibilityState={{ expanded: keysVisible }} onPress={() => setKeysVisible((visible) => !visible)} /> : null}
          <FieldInput containerStyle={styles.dockField} style={styles.dockInput}
            leading={agent ? undefined : <Icon name="terminal" size={14} />}
            accessibilityLabel={agent ? i18n._({ id: "shared.composer.agent.label", message: "Ask the agent" }) : input ? i18n._({ id: "shared.composer.keystrokes.label", message: "Send keystrokes" }) : i18n._({ id: "shared.composer.command.label", message: "Run a command" })}
            accessibilityHint={environment === "preview" ? i18n._({ id: "shared.composer.preview-hint", message: "Local preview. Nothing is sent to a desktop." }) : undefined}
            value={drafts[field]}
            onChangeText={(value) => {
              if (field === "command") editCommand(value);
              else dispatchDrafts({ type: "edit", field, value });
            }}
            placeholder={agent ? i18n._({ id: "shared.composer.agent.placeholder-dock", message: "Message the agent…" }) : input ? i18n._({ id: "shared.composer.keystrokes.placeholder-dock", message: "Send terminal input…" }) : i18n._({ id: "shared.composer.command.placeholder-dock", message: "Enter a command…" })}
            multiline={agent || input}
            autoCapitalize="none"
            autoCorrect={false}
            editable={connected}
            returnKeyType={agent || input ? "default" : "send"}
            onSubmitEditing={() => { if (!agent && !input && valid) void action.run(); }} />
          <Button label={agent ? i18n._({ id: "shared.composer.ask", message: "Ask" }) : input ? i18n._({ id: "shared.composer.send", message: "Send" }) : i18n._({ id: "shared.composer.run", message: "Run" })} size="sm" loading={action.pending}
            disabled={!writable || !valid} onPress={() => { void action.run(); }} />
          {agent ? <IconButton name="stop" label={i18n._({ id: "shared.composer.stop-agent", message: "Stop agent" })} disabled={!writable || stopAgentAction.pending}
            onPress={() => { void stopAgentAction.run(); }} /> : null}
          {!agent && input ? (
            <Button
              label={i18n._({ id: "shared.composer.clear", message: "Clear" })}
              accessibilityLabel={i18n._({ id: "shared.composer.keystrokes.clear-label", message: "Clear terminal input draft" })}
              size="sm"
              variant="ghost"
              disabled={drafts.keystrokes.length === 0}
              onPress={clearKeystrokes}
            />
          ) : null}
        </View>
        <Feedback message={action.error ?? (agent ? stopAgentAction.error : keyError)
          ?? (agent && !question.ok && question.error === "too-large" ? question.message : null)} />
      </View>
    );
  }

  if (mode === "agent") {
    return (
      <View style={styles.section}>
        {aiStatus ? <StatusBadge label={aiStatus} tone="neutral" /> : null}
        <FormField
          label={i18n._({ id: "shared.composer.agent.label", message: "Ask the agent" })}
          value={drafts.query}
          onChangeText={(value) => dispatchDrafts({ type: "edit", field: "query", value })}
          multiline
          autoCapitalize="sentences"
          autoCorrect
          editable={connected}
          placeholder={i18n._({ id: "shared.composer.agent.placeholder", message: "Ask about this session…" })}
          hint={environment === "preview" ? i18n._({ id: "shared.composer.agent.hint-preview", message: "Try a question. Responses are local preview examples." }) : i18n._({ id: "shared.composer.agent.hint", message: "The host answers in the Agent view. Nothing is sent until you ask." })}
        />
        <View style={styles.actions}>
          <Button
            label={i18n._({ id: "shared.composer.ask", message: "Ask" })}
            loading={askAgent.pending}
            disabled={!writable || !question.ok}
            onPress={() => { void askAgent.run(); }}
          />
          <Button
            label={i18n._({ id: "shared.composer.stop-agent", message: "Stop agent" })}
            variant="ghost"
            loading={stopAgentAction.pending}
            disabled={!writable}
            accessibilityHint={environment === "preview" ? i18n._({ id: "shared.composer.stop.hint-preview", message: "Pauses the local preview agent." }) : i18n._({ id: "shared.composer.stop.hint", message: "Asks the host to stop the agent. The host confirms by sharing new output." })}
            onPress={() => { void stopAgentAction.run(); }}
          />
          <Button
            label={i18n._({ id: "shared.composer.clear", message: "Clear" })}
            variant="ghost"
            disabled={drafts.query.length === 0}
            accessibilityLabel={i18n._({ id: "shared.composer.agent.clear-label", message: "Clear agent draft" })}
            onPress={clearQuery}
          />
        </View>
        <Feedback message={askAgent.error ?? stopAgentAction.error ?? (!question.ok && question.error === "too-large" ? question.message : null)} />
      </View>
    );
  }

  return (
    <View style={styles.section}>
      {commandRunning ? (
        <AppText variant="caption" tone="textMuted">{i18n._({ id: "shared.composer.command-running", message: "A command is running on the host." })}</AppText>
      ) : null}
      {entryOptions.length > 1 ? <SegmentedControl
        label={i18n._({ id: "shared.composer.entry-mode", message: "Terminal input mode" })}
        options={entryOptions}
        value={entry}
        onChange={(next) => { setEntry(next); setHistoryIndex(null); }}
      /> : null}
      {entry === "command" ? (
        <View>
          {historyAccessory("form")}
          <View style={styles.row}>
            <View style={styles.field}>
              <FormField
                label={i18n._({ id: "shared.composer.command.label", message: "Run a command" })}
                value={drafts.command}
                onChangeText={editCommand}
                autoCapitalize="none"
                autoCorrect={false}
                editable={connected}
                returnKeyType="send"
                placeholder="make test"
                hint={environment === "preview" ? i18n._({ id: "shared.composer.command.hint-preview", message: "Try a command. Output is simulated in this preview." }) : i18n._({ id: "shared.composer.command.hint", message: "Runs on the host exactly as written." })}
                onSubmitEditing={() => { if (isUsableCommand(drafts.command)) void runCommand.run(); }}
              />
            </View>
            <View style={styles.sendButton}>
              <Button
                label={i18n._({ id: "shared.composer.run", message: "Run" })}
                loading={runCommand.pending}
                disabled={!writable || !isUsableCommand(drafts.command)}
                onPress={() => { void runCommand.run(); }}
              />
            </View>
          </View>
          <Feedback message={runCommand.error} />
        </View>
      ) : (
        <View>
          <View style={styles.row}>
            <View style={styles.field}>
              <FormField
                label={i18n._({ id: "shared.composer.keystrokes.label", message: "Send keystrokes" })}
                value={drafts.keystrokes}
                onChangeText={(value) => dispatchDrafts({ type: "edit", field: "keystrokes", value })}
                multiline
                autoCapitalize="none"
                autoCorrect={false}
                editable={connected}
                placeholder={i18n._({ id: "shared.composer.keystrokes.placeholder", message: "Type to the running terminal…" })}
                hint={i18n._({ id: "shared.composer.keystrokes.hint", message: "Sends text exactly, including line breaks." })}
                style={styles.keysInput}
              />
            </View>
            <View style={styles.sendButton}>
              <Button
                label={i18n._({ id: "shared.composer.send", message: "Send" })}
                loading={sendKeys.pending}
                disabled={!writable || !isUsableKeystrokeText(drafts.keystrokes)}
                onPress={() => { void sendKeys.run(); }}
              />
            </View>
            <View style={styles.sendButton}>
              <Button
                label={i18n._({ id: "shared.composer.clear", message: "Clear" })}
                variant="ghost"
                disabled={drafts.keystrokes.length === 0}
                accessibilityLabel={i18n._({ id: "shared.composer.keystrokes.clear-label", message: "Clear terminal input draft" })}
                onPress={clearKeystrokes}
              />
            </View>
          </View>
          <Feedback message={sendKeys.error} />
          {keysAccessory}
          <Feedback message={keyError} />
        </View>
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  dock: { borderTopWidth: 1, padding: 6, gap: 4 },
  dockRow: { flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: 4 },
  dockField: { flex: 1, flexGrow: 1, flexShrink: 1, flexBasis: 100, minWidth: 0, borderRadius: 6, paddingHorizontal: 8 },
  dockInput: { minHeight: 46, maxHeight: 100 },
  section: { gap: spacing.sm },
  row: { flexDirection: "row", flexWrap: "wrap", alignItems: "flex-end", gap: spacing.sm },
  field: { flexGrow: 1, flexShrink: 1, flexBasis: 200, minWidth: 0 },
  sendButton: { flexShrink: 0, paddingBottom: 1 },
  keysInput: { minHeight: 64 },
  keysScroll: { maxHeight: 60, flexGrow: 0, flexShrink: 1, minWidth: 0 },
  keysContent: { alignItems: "center", gap: spacing.xs, paddingRight: spacing.sm },
  keyButton: { minHeight: 48, minWidth: 48 },
  historyBar: { gap: spacing.xs },
  historyBarDock: { gap: spacing.xs, minWidth: 0 },
  historyScroll: { flexGrow: 0, flexShrink: 1, minWidth: 0 },
  historyContent: { alignItems: "center", gap: spacing.xs, paddingRight: spacing.sm },
  historyButton: { minHeight: 48, minWidth: 48 },
  historyPosition: { flexShrink: 1, minWidth: 0 },
  actions: { flexDirection: "row", flexWrap: "wrap", gap: spacing.sm },
});
