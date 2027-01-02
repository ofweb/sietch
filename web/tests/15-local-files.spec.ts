import { writeFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { expect, go, shot, test } from "./fixtures";

test("inspect live files and pending changes without modifying coverage", async ({
  page,
  world,
  signIn,
}, info) => {
  const name = "pending [2027].txt";
  const path = join(world.laptop.home, "Documents", name);
  writeFileSync(path, "new file");
  try {
    await signIn(page, world.laptop);
    await go(page, "Files");
    await page
      .getByRole("button", { name: "Local files", exact: true })
      .click();
    await page.getByRole("button", { name: "Home folder" }).click();
    const list = page.getByRole("list", { name: "Local files" });
    await list.getByRole("button", { name: "Documents/", exact: true }).click();
    const row = list.getByRole("listitem").filter({ hasText: name });
    await expect(row).toContainText("New");
    await shot(page, info, "local-files");
    await row.getByRole("button", { name: "Show why" }).click();
    const dialog = page.getByRole("dialog");
    await expect(dialog).toContainText("Deciding rule");
    await expect(dialog).toContainText("usb-weekly");
    await dialog
      .getByRole("button", { name: "Close", exact: true })
      .last()
      .click();
    await page.getByRole("button", { name: "Changes", exact: true }).click();
    await expect(row).toContainText("Documents/" + name);
    await shot(page, info, "pending-changes");
  } finally {
    rmSync(path, { force: true });
  }
});

test("review a drive without enrolling a regular folder", async ({
  page,
  world,
  signIn,
}) => {
  await signIn(page, world.laptop);
  await go(page, "Files");
  await page.getByRole("button", { name: "Local files", exact: true }).click();
  await page.getByRole("button", { name: "Removable drive" }).click();
  const dialog = page.getByRole("dialog", { name: "Removable drive" });
  await dialog.getByLabel("Use this drive as").selectOption("split");
  await dialog.getByLabel("Mount point").fill(world.laptop.home);
  await dialog.getByLabel("Existing plan").selectOption("usb-weekly");
  await dialog.getByLabel("New plan name").fill("camera");
  await dialog.getByRole("button", { name: "Review drive" }).click();
  await expect(dialog).toContainText("Cannot identify this drive");
  await expect(
    dialog.getByRole("button", { name: "Confirm drive" }),
  ).toHaveCount(0);
  await dialog.getByRole("button", { name: "Cancel" }).click();
});

test("protect one file on a new schedule and find its next edit", async ({
  page,
  world,
  signIn,
}) => {
  const name = "trip [final].pdf";
  const path = join(world.laptop.home, name);
  writeFileSync(path, "first");
  try {
    await signIn(page, world.laptop);
    await go(page, "Files");
    await page
      .getByRole("button", { name: "Local files", exact: true })
      .click();
    await page.getByRole("button", { name: "Home folder" }).click();
    const row = page
      .getByRole("list", { name: "Local files" })
      .getByRole("listitem")
      .filter({ hasText: name });
    await expect(row).toContainText("No rule");
    await row.getByRole("button", { name: "Show why" }).click();
    const dialog = page.getByRole("dialog", { name: "Backup coverage" });
    await dialog.getByLabel("Back up to").selectOption("+");
    await dialog
      .getByRole("combobox", { name: "Destination", exact: true })
      .selectOption("nas");
    await dialog.getByLabel("Plan name").fill("travel");
    await dialog
      .getByRole("combobox", { name: "Schedule", exact: true })
      .selectOption("manual");
    await expect(dialog).toContainText("Include only this path");
    await dialog.getByRole("button", { name: "Save and back up" }).click();
    await expect(dialog).toContainText("View queued backup");
    await dialog
      .getByRole("button", { name: "Close", exact: true })
      .last()
      .click();
    await expect(async () => {
      await page.getByRole("button", { name: "Refresh", exact: true }).click();
      await expect(row).toContainText("No change detected", { timeout: 1000 });
    }).toPass({ timeout: 20000 });
    await row.getByRole("button", { name: "Show why" }).click();
    await dialog.getByRole("button", { name: "Verify contents" }).click();
    await expect(dialog).toContainText("Up to date");
    await dialog
      .getByRole("button", { name: "Close", exact: true })
      .last()
      .click();
    await expect(row).toContainText("Up to date");
    writeFileSync(path, "second and longer");
    await page.getByRole("button", { name: "Changes", exact: true }).click();
    await page.getByLabel("Show changes").selectOption("changed");
    await expect(row).toContainText("Changed");
    await row.getByRole("button", { name: "Show why" }).click();
    const rule = dialog.getByRole("link", { name: /^#/ }).last();
    const hash = (await rule.getAttribute("href"))!.split("#")[1]!;
    await rule.click();
    await expect(page.getByTestId(hash)).toHaveAttribute(
      "data-selected",
      "true",
    );
  } finally {
    rmSync(path, { force: true });
  }
});

test("cancelling a scan does not give an all-clear", async ({
  page,
  world,
  signIn,
}) => {
  await signIn(page, world.laptop);
  await go(page, "Files");
  await page.route("**/api/request", (route) => {
    if (route.request().postDataJSON().request?.request === "changes") return;
    return route.continue();
  });
  await page.getByRole("button", { name: "Changes", exact: true }).click();
  await page.getByRole("button", { name: "Cancel scan" }).click();
  await expect(page.getByText(/Scan cancelled/)).toBeVisible();
  await expect(page.getByText("No pending changes detected")).toHaveCount(0);
  await page.unroute("**/api/request");
  await page.getByRole("button", { name: "Refresh", exact: true }).click();
  await expect(page.getByText(/paths to review/)).toBeVisible();
});
