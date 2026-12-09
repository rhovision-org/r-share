// Pre-send checks for a pinned acceptance run. Nothing is deployed until the served
// frontend, the node artifact and the live chain identity all match their pins.

import { createHash } from "node:crypto";
import { execSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import type { APIRequestContext } from "@playwright/test";

const repo = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");

export interface Candidate {
  appUrl: string;
  nodeUrl: string;
  frontendSourceSha: string;
  indexSha256: string;
  nodeSourceSha: string;
  nodeBinarySha256: string;
  networkId: string;
  shardId: string;
  genesisBlockHash: string;
  nodeVersion?: string;
}

const REQUIRED = [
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
] as const;

export function enabled(): boolean {
  return process.env.RC_ACCEPT === "1";
}

function requiredEnv(name: (typeof REQUIRED)[number]): string {
  const value = process.env[name];
  if (!value) throw new Error(`${name} is required for a pinned acceptance run`);
  return value;
}

function sha256(bytes: Uint8Array): string {
  return createHash("sha256").update(bytes).digest("hex");
}

function hex(value: string, width: number, label: string): string {
  if (!new RegExp(`^[a-f0-9]{${width}}$`).test(value)) {
    throw new Error(`${label} must be ${width} lowercase hex characters`);
  }
  return value;
}

function git(cwd: string, args: string): string {
  return execSync(`git ${args}`, { cwd, encoding: "utf8" }).trim();
}

/** Verify every pin before the first deploy. Returns the observed evidence. */
export async function verifyCandidate(request: APIRequestContext): Promise<Candidate> {
  for (const name of REQUIRED) requiredEnv(name);
  const candidate: Candidate = {
    appUrl: requiredEnv("RC_APP_URL"),
    nodeUrl: requiredEnv("RC_NODE_URL").replace(/\/+$/, ""),
    frontendSourceSha: hex(requiredEnv("RC_FRONTEND_SHA"), 40, "RC_FRONTEND_SHA"),
    indexSha256: hex(requiredEnv("RC_INDEX_SHA256"), 64, "RC_INDEX_SHA256"),
    nodeSourceSha: hex(requiredEnv("RC_NODE_SOURCE_SHA"), 40, "RC_NODE_SOURCE_SHA"),
    nodeBinarySha256: hex(requiredEnv("RC_NODE_BINARY_SHA256"), 64, "RC_NODE_BINARY_SHA256"),
    networkId: requiredEnv("RC_NETWORK_ID"),
    shardId: requiredEnv("RC_SHARD_ID"),
    genesisBlockHash: hex(requiredEnv("RC_GENESIS_BLOCK_HASH"), 64, "RC_GENESIS_BLOCK_HASH"),
    nodeVersion: process.env.RC_NODE_VERSION,
  };

  // Frontend source and served bytes.
  const head = git(repo, "rev-parse HEAD");
  if (head !== candidate.frontendSourceSha) {
    throw new Error(`the frontend is HEAD ${head}, not ${candidate.frontendSourceSha}`);
  }
  if (process.env.RC_ALLOW_DIRTY !== "1" && git(repo, "status --porcelain") !== "") {
    throw new Error("the frontend worktree is dirty; a pinned run needs the exact commit");
  }
  const served = await request.get(candidate.appUrl);
  if (!served.ok()) throw new Error(`cannot fetch ${candidate.appUrl}: HTTP ${served.status()}`);
  const servedSha = sha256(await served.body());
  if (servedSha !== candidate.indexSha256) {
    throw new Error(`served index.html is ${servedSha}, not ${candidate.indexSha256}`);
  }
  const versionUrl = new URL("version.json", candidate.appUrl).toString();
  const version = await (await request.get(versionUrl)).json();
  if (version.sourceSha !== candidate.frontendSourceSha) {
    throw new Error(`version.json is ${version.sourceSha}, not ${candidate.frontendSourceSha}`);
  }
  if (version.node.replace(/\/+$/, "") !== candidate.nodeUrl) {
    throw new Error(`the build points at ${version.node}, not ${candidate.nodeUrl}`);
  }

  // Node source and binary.
  const nodeHead = git(requiredEnv("RC_NODE_SOURCE_DIR"), "rev-parse HEAD");
  if (nodeHead !== candidate.nodeSourceSha) {
    throw new Error(`the node source is ${nodeHead}, not ${candidate.nodeSourceSha}`);
  }
  const binarySha = sha256(readFileSync(requiredEnv("RC_NODE_BINARY")));
  if (binarySha !== candidate.nodeBinarySha256) {
    throw new Error(`the node binary is ${binarySha}, not ${candidate.nodeBinarySha256}`);
  }

  // Live chain identity.
  const status = await (await request.get(`${candidate.nodeUrl}/api/v1/status`)).json();
  if (status.networkId !== candidate.networkId) {
    throw new Error(`node network ${status.networkId}, not ${candidate.networkId}`);
  }
  if (status.shardId !== candidate.shardId) {
    throw new Error(`node shard ${status.shardId}, not ${candidate.shardId}`);
  }
  if (candidate.nodeVersion && !String(status.version?.node).includes(candidate.nodeVersion)) {
    throw new Error(`node build ${status.version?.node}, not ${candidate.nodeVersion}`);
  }
  const blocks = await (await request.get(`${candidate.nodeUrl}/api/blocks/0/0`)).json();
  const zero = (blocks as { blockNumber?: number; blockHash?: string }[]).find(
    (block) => block.blockNumber === 0,
  );
  if (zero?.blockHash !== candidate.genesisBlockHash) {
    throw new Error(`genesis ${zero?.blockHash}, not ${candidate.genesisBlockHash}`);
  }
  return candidate;
}
