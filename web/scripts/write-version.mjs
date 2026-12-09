// Record the source commit that produced this build. The pinned acceptance runner reads
// dist/version.json and refuses to test a build that is not the requested commit.
import { execSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const webDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repo = resolve(webDir, "..");

function git(args) {
  return execSync(`git ${args}`, { cwd: repo, encoding: "utf8" }).trim();
}

const sourceSha = process.env.GIT_SHA || git("rev-parse HEAD");
if (!/^[a-f0-9]{40}$/.test(sourceSha)) {
  throw new Error(`write-version: expected a 40-hex source commit, got ${sourceSha}`);
}
const version = {
  sourceSha,
  build: sourceSha.slice(0, 7),
  node: process.env.VITE_RSHARE_NODE || "http://localhost:40403",
  builtAt: new Date().toISOString(),
};
writeFileSync(resolve(webDir, "dist", "version.json"), JSON.stringify(version, null, 2) + "\n");
console.log(`write-version: ${version.build}`);
