import { expect, shot, test } from "./fixtures";

test("loading", async ({ page, world, signIn }, info) => {
  await signIn(page, world.laptop);
  await page.route("**/api/request", () => {
    // Never answered: the page stays loading.
  });
  for (const [link, name] of [
    ["Overview", "overview"],
    ["Queue", "queue"],
    ["Devices", "devices"],
    ["Destinations", "destinations"],
  ] as const) {
    await page.getByRole("link", { name: link }).first().click();
    await page.reload();
    await expect(page.getByLabel("Loading").first()).toBeVisible();
    await page.screenshot({ path: `screenshots/${info.project.name}/${name}-loading.png` });
  }
});

test("the daemon can't be reached", async ({ page, world, signIn }, info) => {
  await signIn(page, world.laptop);
  await page.route("**/api/request", (route) => route.abort("connectionrefused"));
  await page.reload();
  await expect(page.getByText("Can't reach sietch").first()).toBeVisible();
  await shot(page, info, "overview-error");
  await page.getByRole("link", { name: "Queue" }).first().click();
  await expect(page.getByText("Can't reach sietch").first()).toBeVisible();
  await page.unroute("**/api/request");
  await page.getByRole("button", { name: "Try again" }).first().click();
  await expect(page.getByRole("region", { name: "Finished" })).toBeVisible();
});

test("a request the daemon refuses says why", async ({ page, world, signIn }, info) => {
  await signIn(page, world.laptop);
  await page.getByRole("link", { name: "Devices" }).first().click();
  await page.getByRole("button", { name: "Invite a computer" }).first().click();
  await page.getByRole("dialog").getByLabel("Its name").fill("not a name!");
  await page.getByRole("dialog").getByRole("button", { name: "Make invite" }).click();
  await expect(page.getByRole("dialog").getByRole("alert")).toBeVisible();
  await shot(page, info, "devices-error");
});

test("signed out", async ({ browser, world }, info) => {
  const origin = new URL(world.laptop.link()).origin;
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.goto(origin);
  await expect(page.getByText("Sign in from this computer")).toBeVisible();
  await shot(page, info, "signed-out");
  // An old link doesn't work twice.
  const link = world.laptop.link();
  await page.goto(link);
  await expect(page.getByRole("navigation", { name: "Main" }).first()).toBeVisible();
  const again = await context.newPage();
  const response = await again.goto(link);
  expect(response?.status()).toBe(403);
  await context.close();
});
