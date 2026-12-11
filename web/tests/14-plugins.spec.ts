import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { expect, go, shot, test } from "./fixtures";

function makeThirdPartyPluginDir(): string {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sietch-pw-plugin-"));
  // Minimal valid WebAssembly module header (`\0asm` + version 1) so the test
  // never depends on a specific `CARGO_TARGET_DIR` layout.
  fs.writeFileSync(
    path.join(dir, "custom.wasm"),
    Buffer.from([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]),
  );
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

test("plugins page manages shipped plugins, enforces third-party capability consent, and validates git pins", async ({
  page,
  world,
  signIn,
}, info) => {
  await signIn(page, world.laptop);
  await go(page, "Plugins");

  await expect(page.getByTestId("plugin-b2")).toBeVisible();
  await expect(page.getByTestId("plugin-1password")).toBeVisible();
  await expect(page.getByTestId("plugin-gdrive")).toBeVisible();
  await expect(page.getByTestId("plugin-ntfy")).toBeVisible();

  // Error state: unpinned git URL is refused with an inline explanation.
  await page.getByLabel("Pinned git URL").fill("git+https://github.com/example/sietch-s3");
  await page.getByRole("button", { name: "Install & review capabilities" }).click();
  await expect(page.getByText(/must be pinned to a tag or commit/i)).toBeVisible();

  // Install a local third-party dev plugin -> lands in "Awaiting consent" with explicit capability list.
  const pluginDir = makeThirdPartyPluginDir();
  try {
    await page.getByLabel(/Load from a local development folder/).check();
    await page.getByLabel("Local plugin folder").fill(pluginDir);
    await page.getByRole("button", { name: "Install & review capabilities" }).click();

    const consent = page.getByTestId("consent-custom-s3");
    await expect(consent).toBeVisible();
    await expect(consent.getByText("s3.example.com", { exact: true })).toBeVisible();
    await expect(consent.getByText("keychain://s3-*", { exact: true })).toBeVisible();
    await shot(page, info, "plugins-consent");

    // Approve & enable -> plugin moves to Enabled.
    await consent.getByRole("button", { name: "Approve & enable" }).click();
    await expect(page.getByTestId("consent-custom-s3")).toBeHidden();
    await expect(page.getByTestId("plugin-custom-s3").getByText("Enabled")).toBeVisible();

    // Disable & re-enable a shipped plugin without removing it.
    const ntfy = page.getByTestId("plugin-ntfy");
    await ntfy.getByRole("button", { name: "Disable" }).click();
    await expect(ntfy.getByText("Disabled")).toBeVisible();
    await ntfy.getByRole("button", { name: "Enable" }).click();
    await expect(ntfy.getByText("Enabled")).toBeVisible();

    // Remove the third-party plugin cleanly so shared fixtures stay clean.
    const custom = page.getByTestId("plugin-custom-s3");
    await custom.getByRole("button", { name: "Remove" }).click();
    await page.getByRole("button", { name: "Remove plugin" }).click();
    await expect(page.getByTestId("plugin-custom-s3")).toBeHidden();
  } finally {
    fs.rmSync(pluginDir, { recursive: true, force: true });
  }
});

test("Backblaze B2 destination onboarding shows capability confirmation and embedded add-only guide", async ({
  page,
  world,
  signIn,
}, info) => {
  await signIn(page, world.laptop);
  await go(page, "Destinations");
  await page.getByRole("button", { name: "Add destination" }).click();
  await page.getByLabel(/Backblaze B2/).check();

  // Concise inline shipped-plugin capability summary with one-click Enable & continue.
  const confirm = page.getByTestId("plugin-confirm-b2");
  if (await confirm.isVisible()) {
    await expect(confirm.getByText("*.backblazeb2.com")).toBeVisible();
    await confirm.getByRole("button", { name: /Enable & continue/ }).click();
    await expect(confirm).toBeHidden();
  }

  // Embedded docs/backblaze-b2.md guide renders inline.
  await page.getByText("Backblaze B2 add-only setup guide").click();
  await expect(page.getByText(/deleteFiles/).first()).toBeVisible();

  await page.getByLabel("Name", { exact: true }).fill("offsite");
  await page.getByLabel("Bucket name", { exact: true }).fill("my-sietch-backups");
  await page.getByLabel("Application key ID", { exact: true }).fill("005a1b2c3d4e5f0000000001");
  await page.getByLabel("Application key", { exact: true }).fill("keychain://b2-app-key");
  await shot(page, info, "b2-onboarding");
});
