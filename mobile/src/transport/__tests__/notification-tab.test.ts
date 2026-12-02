// A tapped notification names its agent's pane: the catalog maps that pane
// to its tab, and the app's own notification links route to it.
import assert from "node:assert/strict";
import { test } from "node:test";

import { parseRelayCatalog, tabForPane } from "../relayCatalog";
import { redirectSystemPath } from "../../../app/+native-intent";

const PANE = "0190a8f2-7c1e-7d11-9b1c-4d0c2c7f2a51";
const DESKTOP = "11111111-2222-4333-8444-555555555555";

function catalog(tabs: unknown[]) {
  return parseRelayCatalog({ projects: [], workspaces: [], tabs });
}

test("a tab's pane id is read, and finds the tab a notification is about", () => {
  const parsed = catalog([
    { id: 7, kind: "terminal", title: "claude", active: false, visible: true, pane: PANE.toUpperCase(), agent_kind: "claude" },
    { id: 8, kind: "terminal", title: "shell", active: true, visible: true },
  ]);
  assert.ok(parsed);
  assert.equal(parsed.tabs[0]!.pane, PANE, "lowercased");
  assert.equal(parsed.tabs[1]!.pane, null, "older desktops send none");
  assert.equal(tabForPane(parsed.tabs, PANE.toUpperCase())?.id, 7);
  assert.equal(tabForPane(parsed.tabs, "00000000-0000-4000-8000-000000000000"), null);
});

test("a malformed pane id is ignored, never dropping the tab", () => {
  const parsed = catalog([{ id: 7, kind: "terminal", title: "t", active: false, visible: true, pane: "../../etc" }]);
  assert.ok(parsed);
  assert.equal(parsed.tabs.length, 1);
  assert.equal(parsed.tabs[0]!.pane, null);
});

test("notification links open the agent's tab, answer it, or the desktop; nothing else gets through", () => {
  assert.equal(redirectSystemPath({ path: `dragent://machine/${DESKTOP}/pane/${PANE}`, initial: true }), `/machine/${DESKTOP}/pane/${PANE}`);
  assert.equal(
    redirectSystemPath({ path: `dragent://machine/${DESKTOP}/answer?pane=${PANE}&choice=allow`, initial: false }),
    `/machine/${DESKTOP}/answer?pane=${PANE}&choice=allow`,
  );
  assert.equal(redirectSystemPath({ path: `dragent://machine/${DESKTOP}`, initial: true }), `/machine/${DESKTOP}`);
  // Anything else stays Home.
  assert.equal(redirectSystemPath({ path: `dragent://machine/${DESKTOP}/pane/not-a-pane`, initial: true }), "/");
  assert.equal(redirectSystemPath({ path: `dragent://machine/../settings`, initial: true }), "/");
  assert.equal(redirectSystemPath({ path: `dragent://machine/${DESKTOP}/answer?pane=${PANE}&choice=rm`, initial: true }), "/");
  assert.equal(redirectSystemPath({ path: `dragent://elsewhere/x`, initial: true }), "/");
});
