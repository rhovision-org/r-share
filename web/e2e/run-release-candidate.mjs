/* global process, console */
// Refuse to run a pinned acceptance without every pin. Not a flaky-test wrapper: a
// missing input is an error, not a skip.
import { spawnSync } from "node:child_process";

const required = [
  "RC_ACCEPT",
  "RC_APP_URL",
  "RC_NODE_URL",
  "RC_FRONTEND_SHA",
  "RC_INDEX_SHA256",
  "RC_NODE_SOURCE_DIR",
  "RC_NODE_SOURCE_SHA",
  "RC_NODE_BINARY",
  "RC_NODE_BINARY_SHA256",
  "RC_NETWORK_ID",
  "RC_SHARD_ID",
  "RC_GENESIS_BLOCK_HASH",
];
const missing = required.filter((name) => !process.env[name]);
if (missing.length) {
  console.error(`Set the release acceptance inputs before running: ${missing.join(", ")}`);
  process.exit(2);
}
if (process.env.RC_ACCEPT !== "1") {
  console.error("RC_ACCEPT must be 1 for a pinned acceptance run");
  process.exit(2);
}
const result = spawnSync(
  process.execPath,
  [
    "node_modules/@playwright/test/cli.js",
    "test",
    "--config=playwright.rc.config.ts",
    "release-candidate.spec.ts",
    "--timeout=300000",
  ],
  { stdio: "inherit" },
);
if (result.error) {
  console.error(result.error.message);
  process.exit(2);
}
process.exit(result.status ?? 2);
