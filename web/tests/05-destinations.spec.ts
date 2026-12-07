import { expect, shot, test } from "./fixtures";

test("destinations show whether they can be reached", async ({ page, world, signIn }, info) => {
  await signIn(page, world.laptop);
  await page.getByRole("link", { name: "Destinations" }).first().click();
  const nas = page.getByTestId("dest-nas");
  await expect(nas.getByText("Ready")).toBeVisible();
  await expect(nas.getByText("documents, videos")).toBeVisible();
  const usb = page.getByTestId("dest-usb");
  await expect(usb.getByText("Can't be reached")).toBeVisible();
  await shot(page, info, "destinations");

  // A destination a plan uses can't be removed; the daemon says why.
  await usb.getByRole("button", { name: "Remove" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Remove" }).click();
  await expect(usb.getByText("used by plan `usb-weekly`")).toBeVisible();

  // The add form, for the screenshots.
  await page.getByRole("button", { name: "Add destination" }).click();
  await page.getByLabel("Google Drive").check();
  await expect(page.getByLabel("Client ID")).toBeVisible();
  await shot(page, info, "destinations-add");
});
