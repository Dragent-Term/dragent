import { useLocalSearchParams } from "expo-router";
import { MachineOpenPaneScreen } from "../../../../src/features/machines/MachineOpenPaneScreen";
import { singleParam } from "../../../../src/machines/routes";

/** A notification was tapped: open the tab of the agent it is about. */
export default function MachineOpenPaneRoute() {
  const params = useLocalSearchParams<{ deviceId?: string | string[]; pane?: string | string[] }>();
  return <MachineOpenPaneScreen deviceId={singleParam(params.deviceId)} pane={singleParam(params.pane)} />;
}
