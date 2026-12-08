// Copying the desk's files to the laptop while the desk is off: one file
// once, then its documents kept up to date, seen and stopped on Devices.
// Before 06-devices, which removes the desk.

import { existsSync, readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";

import { expect, go, shot, test } from "./fixtures";

test("copy another computer's files here, once and kept up to date", async ({
  page,
  world,
  signIn,
}, info) => {
  await signIn(page, world.laptop);

  // Nothing received yet.
  await go(page, "Devices");
  const received = page.getByRole("region", { name: "Received here" });
  await expect(received.getByText("Nothing received yet")).toBeVisible();
  await shot(page, info, "devices-received-empty");

  // One file, once.
  await go(page, "Files");
  await page.getByLabel("Device").selectOption("desk");
  const files = page.getByRole("list", { name: /^Files in / });
  await expect(files.getByRole("button", { name: "budget.txt", exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Actions for budget.txt", exact: true }).click();
  await page.getByRole("menuitem", { name: "Copy to this computer…" }).click();
  const copy = page.getByRole("dialog", { name: "Copy budget.txt to this computer" });
  await expect(copy.getByRole("textbox", { name: "Copy into" })).toHaveValue("~/Downloads");
  await expect(copy.getByRole("radio", { name: /Keep it up to date/ })).toBeDisabled();
  await shot(page, info, "files-copy-once");
  await copy.getByRole("button", { name: "Copy", exact: true }).click();
  await expect(page.getByText("Copying budget.txt")).toBeVisible();
  const once = join(world.laptop.home, "Downloads/budget.txt");
  await expect.poll(() => existsSync(once), { timeout: 20_000 }).toBe(true);
  expect(readFileSync(once, "utf8")).toBe("rent 950\nfood 300\n");

  // The whole folder, kept up to date.
  await files.getByRole("button", { name: "Up a folder" }).click();
  await page.getByRole("button", { name: "Actions for Documents", exact: true }).click();
  await page.getByRole("menuitem", { name: "Copy to this computer…" }).click();
  const keep = page.getByRole("dialog", { name: "Copy Documents to this computer" });
  await keep.getByText("Keep it up to date").click();
  await expect(keep.getByRole("textbox", { name: "Keep the copies in" })).toHaveValue(
    "~/Documents from desk",
  );
  await expect(keep.getByRole("textbox", { name: "Call it" })).toHaveValue("documents");
  await shot(page, info, "files-copy-kept");
  await keep.getByRole("button", { name: "Keep it up to date" }).click();
  await expect(page.getByText("Receiving Documents from desk")).toBeVisible();

  // On Devices: the copies arrive, read from the desk's backups.
  await page.getByRole("link", { name: "See it in Devices" }).click();
  const row = received.getByTestId("receive-documents");
  await expect(row.getByText(/^3 copies ·/)).toBeVisible({ timeout: 30_000 });
  const into = join(world.laptop.home, "Documents from desk");
  expect(readdirSync(into).sort()).toEqual(["budget.txt", "desk.txt", "recipes.txt"]);
  expect(readFileSync(join(into, "recipes.txt"), "utf8")).toBe("bread\n");
  await shot(page, info, "devices-received");

  // Stopping it deletes the copies.
  await row.getByRole("button", { name: "Stop receiving" }).click();
  const stop = page.getByRole("dialog", { name: "Stop receiving documents?" });
  await expect(stop.getByRole("radio", { name: /Delete them/ })).toBeChecked();
  await shot(page, info, "devices-received-stop");
  await stop.getByRole("button", { name: "Stop and delete the copies" }).click();
  await expect(received.getByText("Nothing received yet")).toBeVisible();
  await expect
    .poll(() => (existsSync(into) ? readdirSync(into).length : 0), { timeout: 20_000 })
    .toBe(0);
});

test("received: problems, loading and unreachable", async ({ page, world, signIn }, info) => {
  await signIn(page, world.laptop);
  await go(page, "Devices");
  const home = world.laptop.home;
  const desk = world.desk.home;
  await page.route("**/api/request", async (route) => {
    const body = route.request().postDataJSON() as { request: { request: string } };
    if (body.request.request !== "receive_list") return route.fallback();
    const now = 1_767_571_200 + 3 * 86_400;
    await route.fulfill({
      json: {
        done: {
          response: "receives",
          now,
          receives: [
            {
              name: "photos",
              from: "desk",
              folder: `${desk}/Pictures`,
              into: `${home}/Pictures from desk`,
              matcher: `glob:${desk}/Pictures/**`,
              enabled: true,
              copies: 1204,
              bytes: 3_800_000_000,
              last_at: now - 3600,
              last: {
                receive: "photos",
                from: "desk",
                fetched: 12,
                fetched_bytes: 48_000_000,
                adopted: 0,
                removed: 1,
                in_the_way: [{ path: `${home}/Pictures from desk/cat.jpg`, why: "changed" }],
              },
            },
            {
              name: "music",
              from: "desk",
              folder: `${desk}/Music`,
              into: `${home}/Music from desk`,
              matcher: `glob:${desk}/Music/**`,
              enabled: true,
              copies: 310,
              bytes: 2_100_000_000,
              last_at: now - 600,
              error: { message: "can't reach `nas`: it isn't mounted", causes: [] },
            },
          ],
        },
      },
    });
  });
  await page.reload();
  const problems = page.getByRole("region", { name: "Received here" });
  await expect(problems.getByTestId("receive-photos").getByText("1 file to look at")).toBeVisible();
  await expect(problems.getByTestId("receive-music").getByText("Failed")).toBeVisible();
  await shot(page, info, "devices-received-problems");
  await page.unroute("**/api/request");

  await page.route("**/api/request", async (route) => {
    const body = route.request().postDataJSON() as { request: { request: string } };
    if (body.request.request === "receive_list") {
      // Never answered.
      return;
    }
    await route.fallback();
  });
  await page.reload();
  const received = page.getByRole("region", { name: "Received here" });
  await expect(received.getByLabel("Loading")).toBeVisible();
  // Not `shot`: the page never goes quiet.
  await page.screenshot({
    path: `screenshots/${info.project.name}/devices-received-loading.png`,
    fullPage: true,
  });

  await page.unroute("**/api/request");
  await page.route("**/api/request", async (route) => {
    const body = route.request().postDataJSON() as { request: { request: string } };
    if (body.request.request === "receive_list") {
      await route.abort("connectionrefused");
      return;
    }
    await route.fallback();
  });
  await page.reload();
  await expect(received.getByText("Can't reach sietch")).toBeVisible();
  await shot(page, info, "devices-received-error");
});
