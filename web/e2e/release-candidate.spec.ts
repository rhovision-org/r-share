import { writeFile } from "node:fs/promises";
import { expect, test } from "@playwright/test";
import { enabled, verifyCandidate } from "./rc-guards";
import { createWallet, faucetAndFund, unlockSaved } from "./helpers";

test.skip(!enabled(), "Run with the RC_* pins from e2e/run-release-candidate.mjs.");

test("the pinned browser artifact recovers a write through finality", async ({
  browser,
  request,
}, testInfo) => {
  test.setTimeout(300_000);
  const candidate = await verifyCandidate(request);

  const runId = `rc-${Date.now()}`;
  const page = await browser.newPage();
  await page.goto("/");
  await createWallet(page, runId);
  await faucetAndFund(page);

  await page.goto("/#/provider");
  await page.getByLabel("Profile JSON").fill(JSON.stringify({ name: runId }));

  let deployPosts = 0;
  let deployId: string | undefined;
  await page.route("**/api/v1/deploy", async (route) => {
    const body = route.request().postData() ?? "";
    if (!body.includes(runId)) {
      await route.continue();
      return;
    }
    deployPosts += 1;
    const envelope = JSON.parse(body) as { signature?: string };
    deployId = envelope.signature;
    // The node receives the deploy; the browser loses the response.
    const response = await route.fetch();
    expect(response.status(), "HTTP admission").toBe(200);
    await route.abort("failed");
  });

  await page.getByRole("button", { name: "Register provider" }).click();
  const panel = page.getByRole("region", { name: "Waiting to hear about" });
  await expect(panel).toBeVisible({ timeout: 60_000 });
  expect(deployPosts, "exactly one target POST").toBe(1);
  expect(deployId, "signed receipt").toBeTruthy();

  // Reload: the browser must resume the saved receipt, not re-sign or re-post.
  await page.reload();
  await unlockSaved(page);
  for (let attempt = 0; attempt < 60; attempt += 1) {
    if ((await panel.count()) === 0) break;
    const check = page.getByRole("button", { name: "Check it" });
    if ((await check.count()) > 0) await check.first().click();
    await page.waitForTimeout(2_000);
  }
  await expect(panel).toHaveCount(0, { timeout: 120_000 });
  expect(deployPosts, "a reload and checks never re-post").toBe(1);

  const status = await (
    await request.get(`${candidate.nodeUrl}/api/v1/deploy-status/${deployId}`)
  ).json();
  const success = status.ProcessedWithSuccess ?? status.processedWithSuccess;
  expect(success, "finalized success").toBeTruthy();
  const blockHash = success.block.blockHash as string;
  expect(await (await request.get(`${candidate.nodeUrl}/api/is-finalized/${blockHash}`)).json()).toBe(
    true,
  );
  const block = await (await request.get(`${candidate.nodeUrl}/api/v1/block/${blockHash}`)).json();
  const included = (block.deploys as { sig?: string; cost?: number }[]).find(
    (entry) => entry.sig === deployId,
  );
  expect(included, "the inclusion block lists the deploy").toBeTruthy();

  const evidence = {
    ...candidate,
    runId,
    deployId,
    blockHash,
    blockNumber: success.block.blockNumber,
    deployPosts,
    fee: included?.cost ?? null,
    stage: "finalizedSuccess",
  };
  const path = testInfo.outputPath("rc-evidence.json");
  await writeFile(path, JSON.stringify(evidence, null, 2) + "\n");
  await testInfo.attach("release-candidate-evidence", {
    contentType: "application/json",
    path,
  });
});
