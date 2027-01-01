import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { expect, test } from "@playwright/test";
import { object, required, string } from "../src/lib/decode";
import { shortId } from "../src/lib/format";

const PASSWORD = "e2e-admin-password";

function fixtureAddress(name: "admin1" | "admin2"): string {
  const raw: unknown = JSON.parse(readFileSync(resolve("..", ".devnet", "keystores", name + ".address.json"), "utf8"));
  const data = required(object(raw), "data", object);
  const address = required(data, "address", string);
  if (!address || !address.startsWith("1111")) throw new Error("missing CLI-derived REV identity");
  return address;
}

async function expectProfile(page: import("@playwright/test").Page, address: string) {
  await expect(page.locator(".wallet-chip")).toContainText(shortId(address, 6), { timeout: 30_000 });
  await expect(page.getByRole("button", { name: "Lock" })).toBeVisible();
}

async function expectDistinctSigners(page: import("@playwright/test").Page) {
  const signerTitles = page.locator(".list-row [title]");
  await expect(signerTitles).toHaveCount(2);
  const publicKeys = await signerTitles.evaluateAll((nodes) => nodes.map((node) => node.getAttribute("title")));
  expect(publicKeys.every((key) => Boolean(key))).toBe(true);
  expect(new Set(publicKeys).size).toBe(2);
}

async function importKeystore(page: import("@playwright/test").Page, path: string) {
  await page.goto("/");
  await page.getByRole("button", { name: "Import", exact: true }).first().click();
  await page.getByLabel("Keystore JSON").fill(readFileSync(resolve("..", path), "utf8"));
  await page.getByLabel("Password", { exact: true }).fill(PASSWORD);
  await page.getByRole("button", { name: "Import", exact: true }).last().click();
  await expect(page.getByRole("button", { name: "Lock" })).toBeVisible({ timeout: 30_000 });
}

test("two admin profiles sign a global pause and resume", async ({ page }) => {
  const admin1 = fixtureAddress("admin1");
  const admin2 = fixtureAddress("admin2");
  expect(admin1).not.toBe(admin2);
  await importKeystore(page, ".devnet/keystores/admin1.json");
  await expectProfile(page, admin1);
  const second = await page.context().newPage();
  await importKeystore(second, ".devnet/keystores/admin2.json");
  await expectProfile(second, admin2);
  await second.close();
  await expectProfile(page, admin1);
  await page.getByRole("link", { name: "Admin" }).click();
  await page.getByRole("link", { name: "Explore" }).click();
  await page.getByRole("link", { name: "Admin" }).click();
  await expect(page.getByRole("heading", { name: "Admin and arbitration" })).toBeVisible();

  // The UI reads `share_admin_nonce` and defaults to current + 1n, so the spec
  // does not invent a nonce. Rebuilds after a refusal refetch the nonce.
  await page.getByRole("button", { name: "Build payload" }).click();
  await expect(page.getByRole("button", { name: "Sign with current profile" })).toBeEnabled();
  await page.getByRole("button", { name: "Sign with current profile" }).click();
  const sigStat = page.locator(".stat", { hasText: "Signatures" });
  await expect(sigStat).toContainText("1", { timeout: 30_000 });

  const profileSelect = page.getByLabel("Profile");
  await expect(profileSelect.locator("option")).toHaveCount(3, { timeout: 30_000 });
  const options = await profileSelect.locator("option").evaluateAll((nodes) => nodes.map((node) => (node as HTMLOptionElement).value));
  expect(options.sort()).toEqual(["", admin1, admin2].sort());
  await profileSelect.selectOption({ value: admin2 });
  await page.getByLabel("Password", { exact: true }).fill(PASSWORD);
  await page.getByRole("button", { name: "Switch profile" }).click();
  await expectProfile(page, admin2);
  await expect(page.getByRole("button", { name: "Sign with current profile" })).toBeEnabled({
    timeout: 30_000,
  });
  await page.getByRole("button", { name: "Sign with current profile" }).click();
  await expect(sigStat).toContainText("2", { timeout: 30_000 });
  await expectDistinctSigners(page);
  await page.getByRole("button", { name: "Submit" }).click();

  const pauseStat = page.locator(".stat", { hasText: "Global pause" });
  await expect(pauseStat).toContainText("true", { timeout: 120_000 });

  await expectProfile(page, admin2);
  await page.getByLabel("Action").selectOption("resumeAll");
  await page.getByRole("button", { name: "Build payload" }).click();
  await page.getByRole("button", { name: "Sign with current profile" }).click();
  await profileSelect.selectOption({ value: admin1 });
  await page.getByLabel("Password", { exact: true }).fill(PASSWORD);
  await page.getByRole("button", { name: "Switch profile" }).click();
  await expectProfile(page, admin1);
  await expect(page.getByRole("button", { name: "Sign with current profile" })).toBeEnabled({
    timeout: 30_000,
  });
  await page.getByRole("button", { name: "Sign with current profile" }).click();
  await expect(sigStat).toContainText("2", { timeout: 30_000 });
  await expectDistinctSigners(page);
  await page.getByRole("button", { name: "Submit" }).click();
  await expect(pauseStat).toContainText("false", { timeout: 120_000 });
});
