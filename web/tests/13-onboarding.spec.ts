import { expect, go, shot, test } from "./fixtures";

test("guided google drive onboarding embeds docs, guards dest_init, and supports password generator", async ({
  page,
  world,
  signIn,
}, info) => {
  await signIn(page, world.laptop);
  await go(page, "Destinations");
  await page.getByRole("button", { name: "Add destination" }).click();
  await page.getByLabel(/Google Drive/).check();

  // Embedded docs/google-drive.md guide is rendered inline.
  await expect(page.getByText("Google Drive setup guide")).toBeVisible();
  await page.getByText("Google Drive setup guide").click();
  await expect(page.getByText(/drive\.file/).first()).toBeVisible();

  // Submit button stays disabled without a token reference (no premature dest_init loop).
  await page.getByLabel("Name").fill("cloud");
  await page.getByLabel("Client ID").fill("1234-test.apps.googleusercontent.com");
  await page.getByLabel("Client secret").fill("env://MISSING_SECRET");
  await expect(
    page.getByRole("button", { name: "Add destination" }),
  ).toBeDisabled();

  // Repository password explicit choice + Generate strong password.
  await page.getByLabel(/Store in a secret provider/).check();
  await page.getByRole("button", { name: "Generate strong password" }).click();
  await expect(page.getByText("Generated strong repository password")).toBeVisible();
  await shot(page, info, "gdrive-guided-onboarding");
});
