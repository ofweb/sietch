import { expect, go, input, shot, test, press } from "./fixtures";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

test("the shared Rune overview controls the real queue and respects remote ownership", async ({
  page,
  world,
  signIn,
}, info) => {
  await signIn(page, world.laptop);
  await expect(page.getByText("Backed up 3 days ago")).toBeAttached();
  await expect(page.getByText("Not backed up yet")).toBeAttached();
  await expect(page.getByText(/Failed \d+×|Last run failed/)).toBeAttached();
  await shot(page, info, "overview");
  await press(page, "Pause");
  await expect(page.getByText(/This computer · Queue paused/)).toBeAttached();
  await press(page, "Resume");
  await expect(page.getByText(/This computer · Queue active/)).toBeAttached();
  await press(page, "desk");
  await expect(page.getByText(/Read-only/)).toBeAttached();
  await expect(page.getByText("Overdue")).toBeAttached();
  await expect(page.getByRole("button", { name: "Back up now" })).toHaveCount(0);
  await press(page, "laptop");
  await press(page, "Back up now");
  await expect(page.getByText("Backed up just now")).toBeAttached();
});

test("navigation opens the live Rune views", async ({ page, world, signIn }, info) => {
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  await signIn(page, world.laptop);
  for (const [label, marker] of [
    ["Files", "Kept copies"],
    ["Queue", "Pause"],
    ["Devices", "Invite a computer"],
    ["Destinations", "Local folder"],
    ["Secrets", "Test reference"],
    ["Plugins", "Install plugin"],
    ["Diagnostics", "Copy redacted report"],
    ["Setup", "Join with invite"],
    ["Rules", "Preview"],
  ]) {
    await go(page, label);
    await expect(page.getByRole("button", { name: marker, exact: true }).first()).toBeAttached();
    await shot(page, info, label.toLowerCase());
  }
  await go(page, /^Inbox/);
  await expect(page.getByText(/plan failed/).first()).toBeAttached();
  await shot(page, info, "inbox");
  expect(errors).toEqual([]);
});

test("first run adds a destination and a plan", async ({ page, world, signIn }, info) => {
  await signIn(page, world.fresh);
  await expect(page).toHaveURL(/\/setup$/);
  await press(page, "Local folder");
  await shot(page, info, "new-destination");
  await input(page, "Name", "usb");
  await input(page, "Folder on disk", join(world.dir, "fresh-usb/sietch"));
  await press(page, "Add destination");
  await press(page, "Initialize");
  await press(page, "Confirm");
  await press(page, "Add plan");
  await input(page, "Plan name", "documents");
  await input(page, "Folders to back up, one per line", "~/Documents");
  await press(page, "Add plan");
  await expect(page.getByText("Configuration saved.")).toBeAttached();
  await go(page, "Overview");
  await press(page, "Back up now");
  await expect(page.getByText("Backed up just now")).toBeAttached();
});

test("rule edits are staged, reviewed, saved and reversible", async ({ page, world, signIn }) => {
  const config = () => readFileSync(join(world.laptop.root, "config/sietch.toml"), "utf8");
  const original = config();
  await signIn(page, world.laptop);
  await go(page, "Rules");
  await press(page, "Add rule");
  await input(page, "Name (optional)", "notes");
  await input(page, "Matcher", "glob:~/Notes/**");
  await input(page, "Plans, separated by commas (optional)", "documents");
  await press(page, "Stage rule");
  await press(page, "Review and save");
  expect(config()).toBe(original);
  await press(page, "Confirm");
  await expect(page.getByText("Rules saved.")).toBeAttached();
  expect(config()).toContain("glob:~/Notes/**");
  await press(page, "History");
  await press(page, "Revert");
  await press(page, "Confirm");
  await expect.poll(config).toBe(original);
});

test("kept copies can be stopped without deleting the local files", async ({ page, world, signIn }) => {
  await signIn(page, world.laptop);
  await go(page, "Files");
  await press(page, "desk");
  await expect(page.getByText("budget.txt", { exact: true })).toBeAttached();
  await press(page, "Parent folder");
  await press(page, "Keep a copy");
  const folder = join(world.laptop.home, "FromDesk");
  await input(page, "Name", "from-desk");
  await input(page, "Local folder", folder);
  await press(page, "Keep up to date");
  await expect(page.getByText("Configuration saved.")).toBeAttached();
  await press(page, "Kept copies");
  await press(page, "Update now");
  const copy = join(folder, "budget.txt");
  await expect.poll(() => existsSync(copy)).toBe(true);
  await press(page, "Stop and keep files");
  await press(page, "Confirm");
  await expect(page.getByText(/No folders are kept/)).toBeAttached();
  expect(readFileSync(copy, "utf8")).toContain("rent 950");
});
