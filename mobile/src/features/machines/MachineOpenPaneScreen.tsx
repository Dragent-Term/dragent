import { useEffect, useRef } from "react";
import { View } from "react-native";
import { useLingui } from "@lingui/react";
import { router } from "expo-router";
import { LoadingState } from "../../components";
import { useMachine } from "../../machines/MachineContext";
import { machinePath, machineTabPath } from "../../machines/routes";
import { tabForPane } from "../../transport/relayCatalog";
import { MachineHeader } from "./MachineHeader";

/** Longest wait for the desktop's catalog before showing the desktop instead. */
const GIVE_UP_MS = 15_000;

/**
 * A notification about an agent was tapped: once the desktop's catalog is
 * here, open the tab showing that agent's pane. A tab that's gone, a desktop
 * that doesn't name panes, or no catalog in time: the desktop's screen.
 */
export function MachineOpenPaneScreen({ deviceId, pane }: { deviceId: string; pane: string }) {
  const { catalog } = useMachine();
  const { i18n } = useLingui();
  const t = (id: string, message: string, values?: Record<string, string | number>): string =>
    values === undefined ? i18n._({ id, message }) : i18n._({ id, message, values });
  const done = useRef(false);

  useEffect(() => {
    if (done.current) return;
    if (catalog.status === "loading") return;
    done.current = true;
    const tab = catalog.status === "live" ? tabForPane(catalog.catalog.tabs, pane) : null;
    router.replace(tab ? machineTabPath(deviceId, tab.id) : machinePath(deviceId));
  }, [catalog, deviceId, pane]);

  useEffect(() => {
    const timer = setTimeout(() => {
      if (done.current) return;
      done.current = true;
      router.replace(machinePath(deviceId));
    }, GIVE_UP_MS);
    return () => clearTimeout(timer);
  }, [deviceId]);

  return (
    <View style={{ flex: 1 }}>
      <MachineHeader title={t("machines.open-pane.title", "Opening…")} onBack={() => router.replace(machinePath(deviceId))} backLabel={t("machines.common.back", "Back")} online={null} />
      <LoadingState label={t("machines.open-pane.loading", "Opening the agent's tab…")} />
    </View>
  );
}
