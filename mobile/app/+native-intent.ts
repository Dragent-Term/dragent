import { parsePairLink } from "../src/pairing/pairing";
import { setPendingPairLink } from "../src/pairing/pendingLink";

/**
 * Deep-link entry for pairing (docs/design/e2ee.md §6.2 step 3). The full v2
 * link is parsed and stashed in memory; only a bare route enters
 * navigation — `d`, `k` and above all `p` never become route parameters
 * that navigation state or history keeps. Unparseable links land on the scan
 * screen instead.
 */
export function redirectSystemPath({ path }: { path: string; initial: boolean }): string {
  try {
    const url = new URL(path, "dragent://");
    // `dragent-dev://` links come from a Dragent Dev desktop (built from source).
    if ((url.protocol === "dragent:" || url.protocol === "dragent-dev:") && (url.hostname === "pair" || url.pathname.includes("pair"))) {
      try {
        setPendingPairLink(parsePairLink(url.toString(), __DEV__));
        return "/pair-confirm";
      } catch {
        return "/pair-scan";
      }
    }
    // A notification's own links (Android builds them): open the agent's tab,
    // or answer it. Only these two shapes, with checked parts; anything else
    // stays Home.
    if (url.protocol === "dragent:" && url.hostname === "machine") {
      const [desktop, kind, pane] = url.pathname.split("/").filter(Boolean).map(decodeURIComponent);
      if (desktop && MACHINE_ID.test(desktop)) {
        if (kind === "pane" && pane && PANE_ID.test(pane)) return `/machine/${desktop}/pane/${pane.toLowerCase()}`;
        const answerPane = url.searchParams.get("pane");
        const choice = url.searchParams.get("choice");
        if (kind === "answer" && answerPane && PANE_ID.test(answerPane) && (choice === "allow" || choice === "deny")) {
          return `/machine/${desktop}/answer?pane=${answerPane.toLowerCase()}&choice=${choice}`;
        }
        if (kind === undefined) return `/machine/${desktop}`;
      }
    }
    return "/";
  } catch { return "/"; }
}

const PANE_ID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
/** A desktop's device id: a UUID too (never a path or a query). */
const MACHINE_ID = PANE_ID;
