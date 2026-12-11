import { join } from "node:path";

import { expect, go, shot, test } from "./fixtures";

test("a new computer: lands on setup, empty pages, then setup", async ({ page, world, signIn }, info) => {
  await signIn(page, world.fresh);
  await expect(page).toHaveURL(/\/setup$/);
  await expect(page.getByRole("heading", { name: "Set up backups" })).toBeVisible();
  await shot(page, info, "setup");

  const nav = (name: RegExp | string) => go(page, name);
  await nav("Overview");
  await expect(page.getByText("Nothing is backed up yet")).toBeVisible();
  await shot(page, info, "overview-empty");

  await nav("Queue");
  await expect(page.getByText("Nothing has run yet")).toBeVisible();
  await shot(page, info, "queue-empty");
  await nav(/Inbox/);
  await expect(page.getByText("All good")).toBeVisible();
  await shot(page, info, "inbox-empty");
  await nav("Devices");
  await expect(page.getByText("Only this computer so far")).toBeVisible();
  await shot(page, info, "devices-empty");
  await nav("Destinations");
  await expect(page.getByText("No destinations yet")).toBeVisible();
  await shot(page, info, "destinations-empty");

  // Setup: Step 1 Secrets (one-click OS credential store), Step 2 Destination,
  // Step 3 Plan, and first backup.
  await nav("Overview");
  await page.getByRole("link", { name: "Set up backups" }).click();
  await page.getByRole("button", { name: /Start backing up this computer/ }).click();
  await expect(page.getByText("1. Secrets")).toBeVisible();
  await shot(page, info, "setup-secrets");
  await page.getByRole("button", { name: /This computer's credential store/ }).click();
  await page.getByLabel("Name").fill("usb");
  await page.getByLabel("Folder", { exact: true }).fill(join(world.dir, "fresh-usb/sietch"));
  await shot(page, info, "setup-destination");
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByLabel("Folders to back up")).toBeVisible();
  await page.getByLabel("Folders to back up").fill("~/Documents");
  await page.getByLabel("How often").selectOption("daily 03:00");
  await page.getByRole("button", { name: "Add plan" }).click();
  await expect(page.getByText("Plan documents is ready")).toBeVisible();
  await expect(page.getByText("Only on this computer (back these up)")).toBeVisible();
  await shot(page, info, "setup-recovery");
  await page.getByRole("button", { name: "Back up now" }).click();
  const plan = page.getByTestId("plan-documents");
  await expect(plan.getByText("Backed up just now")).toBeVisible();
  await expect(plan.getByText("to usb · daily 03:00")).toBeVisible();
  await shot(page, info, "overview-first-backup");
});
