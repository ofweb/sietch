import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { appendFileSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { expect, go, input, press, shot, test } from "./fixtures";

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
function scrambled(seed) {
  const out = Buffer.alloc(4096);
  let x = (seed * 0x9e3779b1) >>> 0 || 1;
  for (let i = 0; i < out.length; i += 1) {
    x ^= x << 13;
    x ^= x >>> 17;
    x ^= x << 5;
    out[i] = x & 255;
  }
  return out;
}
/** Runs a plan once the daemon has read the config that adds it. */
async function run(computer, plan) {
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
async function holdARun(laptop, seed) {
  const config = join(laptop.root, "config/sietch.toml");
  if (!readFileSync(config, "utf8").includes("[plan.photos]")) {
    appendFileSync(config, PHOTOS);
    for (let n = 0; n < 8; n += 1) laptop.write(`Pictures/photo-${n}.jpg`, `photo ${n}`);
    await run(laptop, "photos");
  }
  for (let n = 0; n < 8; n += 1) laptop.write(`Pictures/photo-${n}.jpg`, scrambled(seed * 100 + n));
  await run(laptop, "photos");
  const runs = JSON.parse(laptop.sietch("runs", "--plan", "photos", "--json"));
  expect(runs[0].held, "the run is held").toBeTruthy();
  return runs[0].run;
}
function makeThirdPartyPluginDir() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sietch-pw-plugin-"));
  // Minimal valid WebAssembly module header (`\0asm` + version 1) so the test
  // never depends on a specific `CARGO_TARGET_DIR` layout.
  fs.writeFileSync(path.join(dir, "custom.wasm"), Buffer.from([0, 97, 115, 109, 1, 0, 0, 0]));
  fs.writeFileSync(
    path.join(dir, "guide.md"),
    "# Custom S3 Storage\n\nConnect your S3-compatible bucket with scoped credentials.\n",
  );
  fs.writeFileSync(
    path.join(dir, "plugin.toml"),
    `id = "custom-s3"
name = "Custom S3"
version = "0.1.0"
kind = "storage"
summary = "Third-party S3-compatible object storage plugin."
wasm = "custom.wasm"

[[fields]]
key = "bucket"
label = "Bucket"
required = true
placeholder = "my-s3-bucket"

[[capabilities.http]]
target = "s3.example.com"
reason = "Upload and read encrypted backup packs in S3."

[[capabilities.secrets]]
target = "keychain://s3-*"
reason = "Read your S3 access secret from the OS credential store."
`,
  );
  return dir;
}
test("downloads the selected file and browses remote versions", async ({ page, world, signIn }) => {
  await signIn(page, world.laptop);
  await go(page, "Files");
  await expect(page.getByText("letter.txt", { exact: true })).toBeAttached();
  const download = page.waitForEvent("download", { timeout: 15000 });
  await press(page, "Download");
  expect(readFileSync(await (await download).path(), "utf8")).toBe("Dear desk,\n");
  await press(page, "desk");
  await expect(page.getByText("budget.txt", { exact: true })).toBeAttached();
  await press(page, "Versions");
  await expect(page.getByText(/Versions of .*budget.txt/)).toBeAttached();
  await expect(page.getByRole("button", { name: "Restore", exact: true })).toHaveCount(2);
  await press(page, "Restore");
  const folder = join(world.dir, "restored");
  await input(page, "New folder", folder);
  await press(page, "Restore");
  await expect(page.getByText(/Restore .*budget.txt from desk/)).toBeAttached();
  await press(page, "Confirm");
  await expect.poll(() => fs.existsSync(join(folder, "budget.txt"))).toBe(true);
  expect(readFileSync(join(folder, "budget.txt"), "utf8")).toContain("rent 950");
});

test("resolving a secret exposes only redacted diagnostics", async ({ page, world, signIn }) => {
  const secret = "super-secret-playwright-token-99";
  world.laptop.write("secret.txt", secret);
  await signIn(page, world.laptop);
  await go(page, "Secrets");
  await press(page, "Test reference");
  await input(page, "Secret reference", "file://" + join(world.laptop.home, "secret.txt"));
  await press(page, "Test reference");
  await expect(page.getByText(/resolved/i).first()).toBeAttached();
  await expect(page.getByRole("button", { name: "Copy report" })).toBeAttached();
  await expect(page.getByText(secret)).toHaveCount(0);
});

test("network failure allows retry and an expired session gives sign-in instructions", async ({
  page,
  world,
  signIn,
}) => {
  await signIn(page, world.laptop);
  await page.route("**/api/request", (route) => route.abort("connectionrefused"));
  await page.reload();
  await expect(page.getByText(/Can't reach the sietch daemon/)).toBeAttached();
  await page.unroute("**/api/request");
  await press(page, "Try again");
  await expect(page.getByRole("button", { name: "Pause" })).toBeAttached();
  await page.context().clearCookies();
  await page.reload();
  await expect(page.getByText(/open a new sign-in link/)).toBeAttached();
});

test("a held backup needs explicit release", async ({ page, world, signIn }, info) => {
  const held = await holdARun(world.laptop, 127);
  await signIn(page, world.laptop);
  await expect(page.getByRole("button", { name: new RegExp("Run " + held + " held") })).toBeAttached();
  await go(page, /^Inbox/);
  await press(page, "Release run");
  await expect(page.getByText(/Release run .* of photos/)).toBeAttached();
  await shot(page, info, "inbox-release");
  await press(page, "Confirm");
  await expect(page.getByText("Run released.")).toBeAttached();
  expect(
    JSON.parse(world.laptop.sietch("runs", "--plan", "photos", "--json"))[0].held.released_at,
  ).toBeTruthy();
});

test("a local plugin requires approval of its actual grants", async ({ page, world, signIn }) => {
  const dir = makeThirdPartyPluginDir();
  try {
    await signIn(page, world.laptop);
    await go(page, "Plugins");
    await press(page, "Install plugin");
    await input(page, "Source URL or local path", dir);
    await page.getByRole("checkbox").first().click({ force: true });
    await press(page, "Install plugin");
    await expect(page.getByText(/custom-s3 · Disabled/)).toBeAttached();
    await expect(page.getByText(/s3.example.com/).first()).toBeAttached();
    await press(page, "Review and enable");
    await expect(page.getByText(/Allow custom-s3 .*keychain/s)).toBeAttached();
    await press(page, "Confirm");
    await expect(page.getByText(/custom-s3 · Enabled/)).toBeAttached();
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
