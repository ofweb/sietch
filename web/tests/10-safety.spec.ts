import { appendFileSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { expect, go, shot, test } from "./fixtures";
import { DAY, T, type Computer } from "./world";

const PHOTOS = `
[safety]
share = 50
files = 5

[plan.photos]
destination = "nas"
schedule    = "manual"

[[rule]]
name   = "photos"
match  = "glob:~/Pictures/**"
action = "include"
to     = ["photos"]
`;

/** Bytes no two pictures share, like what ransomware leaves. */
function scrambled(seed: number): Buffer {
  const out = Buffer.alloc(4096);
  let x = (seed * 2_654_435_761) >>> 0 || 1;
  for (let i = 0; i < out.length; i += 1) {
    x ^= x << 13;
    x ^= x >>> 17;
    x ^= x << 5;
    out[i] = x & 0xff;
  }
  return out;
}

/** Runs a plan once the daemon has read the config that adds it. */
async function run(computer: Computer, plan: string) {
  for (let attempt = 0; ; attempt += 1) {
    try {
      computer.sietch("run", plan, "--wait");
      return;
    } catch (error) {
      if (attempt > 50) throw error;
      await new Promise((r) => setTimeout(r, 200));
    }
  }
}

/**
 * The laptop's photos plan backs up eight pictures, then every one is
 * overwritten: that run is held. Each project releases its own held run,
 * so it starts from pictures the plan already has.
 */
async function holdARun(laptop: Computer, seed: number): Promise<number> {
  const config = join(laptop.root, "config/sietch.toml");
  if (!readFileSync(config, "utf8").includes("[plan.photos]")) {
    appendFileSync(config, PHOTOS);
    for (let n = 0; n < 8; n += 1) laptop.write(`Pictures/photo-${n}.jpg`, `photo ${n}`);
    await run(laptop, "photos");
  }
  for (let n = 0; n < 8; n += 1) laptop.write(`Pictures/photo-${n}.jpg`, scrambled(seed * 100 + n));
  await run(laptop, "photos");
  const runs = JSON.parse(laptop.sietch("runs", "--plan", "photos", "--json")) as {
    run: number;
    held?: { released_at?: number };
  }[];
  expect(runs[0].held, "the run is held").toBeTruthy();
  return runs[0].run;
}

test("a held run shows everywhere, and is released from the inbox", async ({ page, world, signIn }, info) => {
  const held = await holdARun(world.laptop, Date.now() % 100_000);
  await signIn(page, world.laptop);

  // The overview marks the plan.
  const photos = page.getByTestId("device-laptop").getByTestId("plan-photos");
  await expect(photos.getByTestId("held-chip")).toHaveText(`Run ${held} held`);
  await shot(page, info, "overview-held");

  // The inbox says what happened, first.
  await go(page, /Inbox/);
  const inbox = page.getByRole("region", { name: "Inbox" });
  const item = inbox.getByTestId("inbox-run_held");
  await expect(item).toContainText(`Run ${held} of photos on laptop is held`);
  await expect(item).toContainText("8 of its 8 files changed or went (100%)");
  await expect(inbox.getByRole("listitem").first()).toHaveAttribute("data-testid", "inbox-run_held");
  await shot(page, info, "inbox-held");

  // Releasing asks first, with what changed.
  await item.getByRole("button", { name: "Release…" }).click();
  const dialog = page.getByRole("dialog", { name: `Release run ${held} of photos?` });
  await expect(dialog.getByTestId("held-changes").getByRole("listitem")).toHaveCount(6);
  await expect(dialog.getByTestId("held-changes")).toContainText("photo-0.jpg (changed)");
  await expect(dialog).toContainText("and 2 more");
  await expect(dialog).toContainText(`in ${world.laptop.home}/Pictures:`);
  await shot(page, info, "inbox-release");
  await dialog.getByRole("button", { name: "Release" }).click();
  await expect(dialog).toBeHidden();
  await expect(item).toBeHidden();

  // Released, the run says so, and the overview no longer marks the plan.
  const runs = JSON.parse(world.laptop.sietch("runs", "--plan", "photos", "--json")) as {
    held?: { released_at?: number };
  }[];
  expect(runs[0].held?.released_at).toBeTruthy();
  await go(page, "Overview");
  await expect(photos.getByTestId("held-chip")).toHaveCount(0);
});

test("inbox: alerts from other computers, loading, unreachable and empty", async ({ page, world, signIn }, info) => {
  await signIn(page, world.laptop);
  await go(page, /Inbox/);
  const now = T + 3 * DAY;
  const mock = (items: unknown[]) =>
    page.route("**/api/request", async (route) => {
      const body = route.request().postDataJSON() as { request: { request: string } };
      if (body.request.request !== "inbox") return route.fallback();
      await route.fulfill({ json: { done: { response: "inbox", now, device: "laptop", items } } });
    });

  await mock([
    {
      kind: "run_held",
      device: "desk",
      plan: "documents",
      run: 14,
      started_at: now - 2 * 3600,
      changed: 1180,
      removed: 64,
      before: 1302,
    },
    {
      kind: "check_failed",
      device: "laptop",
      destination: "nas",
      at: now - 600,
      error: { message: "the check of this device's repository in `nas` found problems", causes: [] },
    },
    {
      kind: "plan_failed",
      device: "laptop",
      plan: "usb-weekly",
      since: now - 2 * DAY,
      failures: 4,
      error: { message: "can't reach `usb`: it isn't mounted", causes: [] },
    },
  ]);
  await page.reload();
  const inbox = page.getByRole("region", { name: "Inbox" });
  const desk = inbox.getByTestId("inbox-run_held");
  await expect(desk).toContainText("Only desk can release it.");
  await expect(desk.getByRole("button", { name: "Release…" })).toHaveCount(0);
  await expect(inbox.getByTestId("inbox-check_failed").getByRole("button", { name: "Check again" })).toBeVisible();
  await expect(inbox.getByTestId("inbox-plan_failed")).toContainText("Failing since 2 days ago.");
  await shot(page, info, "inbox-alerts");

  await page.unroute("**/api/request");
  await mock([]);
  await page.reload();
  await expect(page.getByText("All good")).toBeVisible();
  await shot(page, info, "inbox-empty");

  await page.unroute("**/api/request");
  await page.route("**/api/request", async (route) => {
    const body = route.request().postDataJSON() as { request: { request: string } };
    // Never answered.
    if (body.request.request === "inbox") return;
    await route.fallback();
  });
  await page.reload();
  await expect(page.getByLabel("Loading").first()).toBeVisible();
  // Not `shot`: the page never goes quiet.
  await page.screenshot({ path: `screenshots/${info.project.name}/inbox-loading.png`, fullPage: true });

  await page.unroute("**/api/request");
  await page.route("**/api/request", async (route) => {
    const body = route.request().postDataJSON() as { request: { request: string } };
    if (body.request.request === "inbox") {
      await route.abort("connectionrefused");
      return;
    }
    await route.fallback();
  });
  await page.reload();
  await expect(page.getByText("Can't reach sietch")).toBeVisible();
  await shot(page, info, "inbox-error");
});
