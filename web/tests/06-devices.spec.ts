import { join } from "node:path";

import { expect, go, shot, test } from "./fixtures";
import { Computer } from "./world";

test("invite a computer, join it, and remove a lost one", async ({ browser, page, world, signIn }, info) => {
  await signIn(page, world.laptop);
  await go(page, "Devices");
  const list = page.getByRole("region", { name: "Devices" });
  await expect(list.getByTestId("device-desk").getByText("Not heard from for a while")).toBeVisible();
  await shot(page, info, "devices");

  // Invite a third computer, and join it from its own UI.
  await page.getByRole("button", { name: "Invite a computer" }).first().click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Its name").fill("den");
  await dialog.getByRole("button", { name: "Make invite" }).click();
  const invite = await dialog.getByLabel("Invite").textContent();
  expect(invite).toContain('device = "den"');
  await shot(page, info, "devices-invite");
  await dialog.getByRole("button", { name: "Done" }).click();
  await expect(list.getByTestId("invited-den")).toBeVisible();

  const den = new Computer(join(world.dir, `den-${info.project.name}`), null);
  await den.start();
  try {
    const context = await browser.newContext();
    const denPage = await context.newPage();
    await signIn(denPage, den);
    await expect(denPage).toHaveURL(/\/setup$/);
    await denPage.getByRole("button", { name: /Join my other computers/ }).click();
    await denPage.getByLabel("Invite").fill(invite ?? "");
    const joinButton = denPage.getByRole("button", { name: "Join", exact: true });
    await expect(joinButton).toBeDisabled();
    await denPage.getByRole("button", { name: "Review invite" }).click();
    await expect(denPage.getByText("Invite for den from laptop")).toBeVisible();
    await joinButton.click();
    await expect(denPage.getByText("This computer is den now")).toBeVisible();
    await context.close();
  } finally {
    den.stop();
  }

  // The desk is lost: take it out.
  await list.getByTestId("device-desk").getByRole("button", { name: "Remove" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Remove desk" }).click();
  await expect(list.getByTestId("device-desk").getByText("Removed", { exact: true })).toBeVisible();
});
