import { expect, go, shot, test } from "./fixtures";

test("diagnostics shows system health and copies redacted markdown", async ({
  page,
  world,
  signIn,
}, info) => {
  await signIn(page, world.laptop);
  await go(page, "Diagnostics");
  await expect(page.getByRole("heading", { name: "Diagnostics" })).toBeVisible();
  await expect(page.getByRole("region", { name: "Daemon and binary" })).toBeVisible();
  await expect(page.getByText("Reachable").first()).toBeVisible();
  await expect(page.getByRole("region", { name: "Linux service and desktop" })).toBeVisible();
  await expect(page.getByText("Linger", { exact: true })).toBeVisible();
  await expect(
    page.getByRole("region", { name: "Credential store and external tools" }),
  ).toBeVisible();
  await expect(page.getByText("systemd-creds --user")).toBeVisible();
  await shot(page, info, "diagnostics-populated");

  // Copy diagnostics copies Markdown and updates button label.
  await page.evaluate(() => {
    let copied = "";
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: {
        writeText: async (text: string) => {
          copied = text;
          (window as unknown as { __copiedDiag?: string }).__copiedDiag = copied;
        },
      },
    });
  });
  await page.getByRole("button", { name: "Copy diagnostics" }).click();
  await expect(page.getByRole("button", { name: "Copied diagnostics" })).toBeVisible();
  const markdown = await page.evaluate(
    () => (window as unknown as { __copiedDiag?: string }).__copiedDiag ?? "",
  );
  expect(markdown).toContain("## Sietch Diagnostics");
  expect(markdown).toContain("### Credential store");
});

test("diagnostics loading and error states", async ({ page, world, signIn }, info) => {
  await signIn(page, world.laptop);
  await go(page, "Diagnostics");
  await expect(page.getByRole("heading", { name: "Diagnostics" })).toBeVisible();

  await page.route("**/api/request", () => {
    // Keep pending for loading state.
  });
  await page.reload();
  await expect(page.getByLabel("Loading").first()).toBeVisible();
  await page.screenshot({ path: `screenshots/${info.project.name}/diagnostics-loading.png` });

  await page.unroute("**/api/request");
  await page.route("**/api/request", (route) => route.abort("connectionrefused"));
  await page.reload();
  await expect(page.getByText("Can't reach sietch").first()).toBeVisible();
  await shot(page, info, "diagnostics-error");
});
