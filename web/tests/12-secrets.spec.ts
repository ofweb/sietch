import { writeFileSync } from "node:fs";
import { join } from "node:path";

import { expect, go, shot, test } from "./fixtures";

test("secrets page shows OS credential store, 1Password guide, and tests references without leaking values", async ({
  page,
  world,
  signIn,
}, info) => {
  const secretValue = "super-secret-playwright-token-99";
  const secretPath = join(world.laptop.home, "secret-test.txt");
  writeFileSync(secretPath, `${secretValue}\n`);

  await signIn(page, world.laptop);
  await go(page, "Secrets");
  await expect(page.getByRole("heading", { name: "Secrets" })).toBeVisible();
  await expect(
    page.getByRole("region", { name: "This computer's credential store" }),
  ).toBeVisible();
  await expect(page.getByText("systemd-creds --user").first()).toBeVisible();

  // Test a file:// reference through the daemon: shows byte length + debug log, never value.
  await page.getByRole("textbox", { name: "Secret reference" }).fill(`file://${secretPath}`);
  await page.getByRole("button", { name: "Test reference" }).click();
  await expect(page.getByText(`Resolved (${secretValue.length} bytes`)).toBeVisible();
  await expect(page.getByText(secretValue)).toHaveCount(0);
  await expect(page.getByText("Debug log (")).toBeVisible();
  await expect(page.getByRole("button", { name: "Copy diagnostics" })).toBeVisible();

  // Open the 1Password onboarding panel and inspect embedded guide.
  await page.getByRole("button", { name: "Add 1Password" }).click();
  await expect(page.getByText("1Password setup guide")).toBeVisible();
  await page.getByText("1Password setup guide").click();
  await expect(page.getByText("Create a read-only Service Account token")).toBeVisible();
  await shot(page, info, "secrets-populated");
});

test("secrets page loading and error states", async ({ page, world, signIn }, info) => {
  await signIn(page, world.laptop);
  await go(page, "Secrets");
  await expect(page.getByRole("heading", { name: "Secrets" })).toBeVisible();

  await page.route("**/api/request", () => {
    // Hold pending for loading state.
  });
  await page.reload();
  await expect(page.getByLabel("Loading").first()).toBeVisible();
  await page.screenshot({ path: `screenshots/${info.project.name}/secrets-loading.png` });

  await page.unroute("**/api/request");
  await page.route("**/api/request", (route) => route.abort("connectionrefused"));
  await page.reload();
  await expect(page.getByText("Can't reach sietch").first()).toBeVisible();
  await shot(page, info, "secrets-error");
});
