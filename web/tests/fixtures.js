// The world each project's tests share, and signing a page in to one of
// its computers.
import { test as base, expect } from "@playwright/test";
import { mkdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { makeWorld } from "./world";
export const test = base.extend({
  world: [
    async ({}, use) => {
      const world = await makeWorld();
      await use(world);
      world.stop();
    },
    {
      scope: "worker",
      timeout: 12e4,
    },
  ],
  signIn: async ({}, use) => {
    await use(async (page, computer) => {
      await page.goto(computer.link());
      await expect(page.locator("[data-rune-a11y]")).toBeAttached();
      await expect(page.getByRole("button", { name: "Refresh" })).toBeAttached();
    });
  },
});
export { expect };
/** Saves a screenshot for the pull request: screenshots/<project>/<name>.png. */
export async function shot(page, info, name) {
  const dir = resolve(import.meta.dirname, "../screenshots", info.project.name);
  mkdirSync(dir, { recursive: true });
  await page.evaluate(() => document.fonts.ready.then(() => true));
  await page.screenshot({
    path: join(dir, `${name}.png`),
    fullPage: true,
  });
}
// Rune mirrors each control at its canvas coordinates for assistive technology.
export async function press(page, name) {
  const button = page.getByRole("button", { name, exact: typeof name === "string" }).first();
  await expect(button).toBeAttached();
  await expect(page.getByText("Loading…", { exact: true })).toHaveCount(0);
  // Rune scrolls the canvas internally. DOM scrollIntoView cannot move it.
  const { width, height } = page.viewportSize();
  for (let i = 0; i < 12; i++) {
    const box = await button.boundingBox();
    if (!box || (box.y >= 0 && box.y + box.height < height)) break;
    await page.mouse.move(width * 0.75, height * 0.6);
    await page.mouse.wheel(0, box.y - height / 2);
    await page.evaluate(
      () =>
        new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))),
    );
  }
  await button.click({ force: true });
}
export async function go(page, name) {
  if (page.viewportSize().width < 760) await press(page, "Menu");
  await press(page, name);
  await expect(page.getByRole("heading", { name, exact: typeof name === "string" })).toBeAttached();
  await expect(page.getByText("Loading…", { exact: true })).toHaveCount(0);
}
export const input = async (page, label, value) => {
  const edit = page.getByRole("textbox", { name: label, exact: true }).first();
  await edit.click({ force: true });
  await page.keyboard.press("Control+a");
  await page.keyboard.insertText(value);
};
