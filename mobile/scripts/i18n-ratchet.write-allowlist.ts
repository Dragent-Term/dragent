/**
 * Regenerate the ratchet allowlist after an intentional migration.
 * Usage: `tsx scripts/i18n-ratchet.write-allowlist.ts` — then REVIEW the diff:
 * every entry must be a justified grandfather (or a glossary/technical
 * literal per contract §2.8). Never hand-edit the JSON to silence the gate.
 */
import { writeFileSync } from "node:fs";
import { ALLOWLIST_PATH, collectRawStrings } from "./i18n-ratchet";

const current = collectRawStrings();
writeFileSync(ALLOWLIST_PATH, `${JSON.stringify(current, null, 2)}\n`, "utf8");
console.log(`wrote ${current.length} entries to ${ALLOWLIST_PATH}`);
