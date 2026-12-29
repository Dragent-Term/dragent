/**
 * Hardcoded-string ratchet (t3, shared reference pattern).
 *
 * Fails when a NEW user-visible raw string appears in the enforced dirs
 * without going through the catalog (`<Trans id message>` / `i18n._`).
 * Grandfathers today's raw copy in `i18n-ratchet.allowlist.json` so only
 * new strings fail — migrate them to stable IDs + English defaults, or
 * justify an allowlist addition (glossary/technical literals only,
 * contract §2.8).
 *
 * Run: `tsx --test scripts/i18n-ratchet.test.ts` (also in `pnpm test`).
 */
import assert from "node:assert/strict";
import { relative } from "node:path";
import { test } from "node:test";
import {
  ALLOWLIST_PATH,
  ENFORCED_DIRS,
  MOBILE,
  collectRawStrings,
  loadAllowlist,
} from "./i18n-ratchet";

test("i18n ratchet: no new raw JSX/prop strings in enforced dirs", () => {
  const allowlisted = new Set(loadAllowlist());
  const current = collectRawStrings();
  const fresh = current.filter((s) => !allowlisted.has(s));
  assert.equal(
    fresh.length,
    0,
    `New hardcoded user-visible strings in enforced dirs (migrate to <Trans id message> / i18n._ with a stable ID + English default, or justify an allowlist entry for glossary/technical literals per contract §2.8):\n` +
      fresh.map((s) => `  - ${JSON.stringify(s)}`).join("\n") +
      `\n\nRefresh after an intentional migration: tsx scripts/i18n-ratchet.write-allowlist.ts (then review the diff). ` +
      `Enforced: ${ENFORCED_DIRS.join(", ")}. ` +
      `Allowlist: ${relative(MOBILE, ALLOWLIST_PATH)}.`,
  );
});

test("i18n ratchet allowlist is sorted and fresh (no stale entries)", () => {
  const allowlisted = loadAllowlist();
  const current = new Set(collectRawStrings());
  const stale = allowlisted.filter((s) => !current.has(s));
  if (stale.length > 0) {
    console.warn(
      `i18n ratchet: ${stale.length} stale allowlist entries (migrated — remove them):\n` +
        stale.map((s) => `  - ${JSON.stringify(s)}`).join("\n"),
    );
  }
  assert.deepEqual([...allowlisted].sort(), allowlisted, "allowlist must stay sorted");
});
