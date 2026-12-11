import { expect, isPhone, shot, test } from "./fixtures";

test("the overview shows every computer and its plans", async ({ page, world, signIn }, info) => {
  await signIn(page, world.laptop);
  const laptop = page.getByTestId("device-laptop");
  await expect(laptop.getByText("This computer")).toBeVisible();
  await expect(laptop.getByTestId("plan-documents").getByText("Backed up 3 days ago")).toBeVisible();
  await expect(laptop.getByTestId("plan-videos").getByText("Not backed up yet")).toBeVisible();
  await expect(laptop.getByTestId("plan-usb-weekly").getByText(/Last run failed|Failed \d+×/)).toBeVisible();

  // The readouts sum up this computer's plans before the detail.
  const readouts = page.getByTestId("readouts");
  await expect(readouts.getByRole("definition").first()).toHaveText("1/3");
  await expect(readouts.getByText("Failing").locator("+ dd")).toHaveText("1");

  // The desk is off: read-only, silent for a while, its daily plan overdue.
  const desk = page.getByTestId("device-desk");
  await expect(desk.getByText("read-only")).toBeVisible();
  await expect(desk.getByText("Not heard from for a while")).toBeVisible();
  await expect(desk.getByTestId("plan-documents").getByText("Overdue")).toBeVisible();
  await expect(desk.getByRole("button", { name: "Back up now" })).toHaveCount(0);

  // The inbox counts what needs looking at.
  await expect(page.getByLabel("3 to look at").first()).toBeAttached();
  await shot(page, info, "overview");

  // Backing up by hand shows up live, through the event socket.
  await laptop.getByTestId("plan-documents").getByRole("button", { name: "Back up now" }).click();
  await expect(laptop.getByTestId("plan-documents").getByText("Backed up just now")).toBeVisible();
});

// The AGPL asks that people using sietch over the network can get its source.
test("every page links to sietch's source code", async ({ page, world, signIn }, info) => {
  await signIn(page, world.laptop);
  if (isPhone(info)) await page.getByRole("button", { name: "More" }).click();
  const link = page.getByRole("link", { name: "Source code" }).locator("visible=true");
  await expect(link).toHaveAttribute("href", "https://github.com/ofweb/sietch");
  await shot(page, info, "source-link");
});
