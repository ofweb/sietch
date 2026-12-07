import { expect, shot, test } from "./fixtures";

test("the inbox lists every computer's problems", async ({ page, world, signIn }, info) => {
  await signIn(page, world.laptop);
  await page.getByRole("link", { name: /Inbox/ }).first().click();
  const inbox = page.getByRole("region", { name: "Inbox" });
  await expect(inbox.getByText("usb-weekly on laptop failed")).toBeVisible();
  await expect(inbox.getByText("desk hasn't been heard from")).toBeVisible();
  await expect(inbox.getByText("documents on desk is overdue")).toBeVisible();
  // Only this computer's plans can be started from here.
  await expect(inbox.getByRole("button", { name: "Back up now" })).toHaveCount(1);
  await shot(page, info, "inbox");
});
