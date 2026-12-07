// The world each project's tests share, and signing a page in to one of
// its computers.

import { test as base, expect, type Page, type TestInfo } from "@playwright/test";
import { mkdirSync } from "node:fs";
import { join, resolve } from "node:path";

import { makeWorld, type Computer, type World } from "./world";

export const test = base.extend<{ signIn: (page: Page, computer: Computer) => Promise<void> }, { world: World }>({
  world: [
    // eslint-disable-next-line no-empty-pattern
    async ({}, use) => {
      const world = await makeWorld();
      await use(world);
      world.stop();
    },
    { scope: "worker", timeout: 120_000 },
  ],
  signIn: async ({}, use) => {
    await use(async (page, computer) => {
      await page.goto(computer.link());
      await expect(page.getByRole("navigation", { name: "Main" }).first()).toBeVisible();
    });
  },
});

export { expect };

/** Saves a screenshot for the pull request: screenshots/<project>/<name>.png. */
export async function shot(page: Page, info: TestInfo, name: string) {
  const dir = resolve(import.meta.dirname, "../screenshots", info.project.name);
  mkdirSync(dir, { recursive: true });
  await page.waitForLoadState("networkidle").catch(() => {});
  await page.screenshot({ path: join(dir, `${name}.png`), fullPage: true });
}

/** Whether the layout is the phone one. */
export const isPhone = (info: TestInfo) => info.project.name === "phone";

/** Opens a page from the navigation; on a phone, some are under More. */
export async function go(page: Page, name: string | RegExp) {
  const link = page.getByRole("link", { name }).first();
  if (!(await link.isVisible())) await page.getByRole("button", { name: "More" }).click();
  await link.click();
}
