import type { NextConfig } from "next";
import path from "node:path";

const nextConfig: NextConfig = {
  // The shared i18n skeleton lives in <repo>/packages/i18n, outside the
  // app root. Turbopack does not resolve files outside its root (direct
  // relative escapes are unsupported), so the root is widened to the
  // repository worktree that holds the app, its node_modules, and the
  // shared package. Imports stay relative (../../../packages/i18n/…),
  // the same pattern t2's proof files use.
  turbopack: {
    root: path.join(__dirname, ".."),
  },
  allowedDevOrigins: ['solar-e7758b.dragent.dev'],
};

export default nextConfig;
