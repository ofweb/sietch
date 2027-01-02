import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { expect, shot, test } from "./fixtures";

test("find another computer's file and restore an older version", async ({
  page,
  world,
  signIn,
}, info) => {
  await signIn(page, world.laptop);
  await page.getByRole("link", { name: "Files", exact: true }).first().click();
  // This computer's files open where they are: only its documents have
  // been backed up.
  const files = page.getByRole("list", { name: /^Files in / });
  await expect(files.getByRole("button", { name: "letter.txt", exact: true })).toBeVisible();
  await expect(files.getByRole("button", { name: "taxes/", exact: true })).toBeVisible();
  await shot(page, info, "files");

  // The desk is off; its files are in this computer's catalog.
  await page.getByLabel("Device").selectOption("desk");
  await expect(files.getByRole("button", { name: "budget.txt", exact: true })).toBeVisible();
  await expect(files.getByRole("button", { name: "recipes.txt", exact: true })).toBeVisible();

  // Its budget has two versions; the older one is restored into a folder.
  await files.getByRole("button", { name: "budget.txt", exact: true }).click();
  const versions = page.getByRole("dialog", { name: "Versions of budget.txt" });
  await expect(versions.getByRole("list", { name: "Versions" }).getByRole("listitem")).toHaveCount(2);
  await expect(versions.getByText("Current")).toBeVisible();
  await shot(page, info, "files-versions");
  await versions.getByRole("listitem").nth(1).getByRole("button", { name: "Restore…" }).click();
  const restore = page.getByRole("dialog", { name: "Restore budget.txt" });
  await expect(restore.getByRole("textbox", { name: "Restore into" })).toHaveValue(/^~\/Restored\/desk /);
  const to = join(world.dir, `restored-${info.project.name}`);
  await restore.getByRole("textbox", { name: "Restore into" }).fill(to);
  await shot(page, info, "files-restore");
  await restore.getByRole("button", { name: "Restore", exact: true }).click();
  await expect(page.getByText("Restoring budget.txt")).toBeVisible();
  const restored = join(to, world.desk.home, "Documents/budget.txt");
  await expect.poll(() => existsSync(restored), { timeout: 20_000 }).toBe(true);
  expect(readFileSync(restored, "utf8")).toBe("rent 900\n");

  // In place asks for a second look.
  await files.getByRole("button", { name: "budget.txt", exact: true }).click();
  await versions.getByRole("listitem").nth(1).getByRole("button", { name: "Restore…" }).click();
  await restore.getByText("Where it was").click();
  await expect(restore.getByText("This replaces what's there now")).toBeVisible();
  await expect(restore.getByRole("button", { name: "Restore over it" })).toBeVisible();
  await shot(page, info, "files-restore-in-place");
  await restore.getByRole("button", { name: "Cancel" }).click();

  // The two runs compared: the budget changed, the recipes are new.
  await page.getByRole("button", { name: "Compare runs" }).click();
  const compare = page.getByRole("dialog", { name: "Compare Documents" });
  const differences = compare.getByRole("list", { name: "Differences" });
  await expect(differences.getByRole("listitem")).toHaveCount(2);
  await expect(differences.getByText("recipes.txt")).toBeVisible();
  await expect(differences.getByText("budget.txt")).toBeVisible();
  await expect(compare.getByText("1 added · 0 removed · 1 changed")).toBeVisible();
  await shot(page, info, "files-compare");
  await compare.getByRole("button", { name: "Close" }).click();

  // As the first run had it: no recipes yet.
  await page.getByLabel("As of").selectOption("1");
  await expect(files.getByRole("button", { name: "budget.txt", exact: true })).toBeVisible();
  await expect(files.getByRole("button", { name: "recipes.txt", exact: true })).toHaveCount(0);

  // A download is the file as that run had it.
  await page.getByRole("button", { name: "Actions for budget.txt", exact: true }).click();
  const [download] = await Promise.all([
    page.waitForEvent("download"),
    page.getByRole("menuitem", { name: "Download" }).click(),
  ]);
  expect(download.suggestedFilename()).toBe("budget.txt");
  const saved = join(world.dir, `download-${info.project.name}.txt`);
  await download.saveAs(saved);
  expect(readFileSync(saved, "utf8")).toBe("rent 900\n");
});

test("files: nothing yet, loading and unreachable", async ({ page, world, signIn }, info) => {
  await signIn(page, world.laptop);
  await page.route("**/api/request", async (route) => {
    const body = route.request().postDataJSON() as { request: { request: string } };
    if (body.request.request === "runs") {
      await route.fulfill({
        json: { done: { response: "runs", device: "laptop", runs: [] } },
      });
    } else {
      await route.fallback();
    }
  });
  await page.goto(new URL("/files", page.url()).toString());
  await expect(page.getByText("Nothing backed up yet")).toBeVisible();
  await shot(page, info, "files-empty");

  await page.unroute("**/api/request");
  await page.route("**/api/request", () => {
    // Never answered.
  });
  await page.reload();
  await expect(page.getByLabel("Loading").first()).toBeVisible();
  await page.screenshot({ path: `screenshots/${info.project.name}/files-loading.png` });

  await page.unroute("**/api/request");
  await page.route("**/api/request", (route) => route.abort("connectionrefused"));
  await page.reload();
  await expect(page.getByText("Can't reach sietch").first()).toBeVisible();
  await shot(page, info, "files-error");
});
