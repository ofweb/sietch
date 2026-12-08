import { readFileSync } from "node:fs";
import { join } from "node:path";

import { expect, go, shot, test } from "./fixtures";

test("change the rules, see what they pick, and go back", async ({ page, world, signIn }, info) => {
  const config = () => readFileSync(join(world.laptop.root, "config/sietch.toml"), "utf8");
  const original = config();
  // Earlier specs may have changed the config too (receiving does).
  const before = (JSON.parse(world.laptop.sietch("config", "history", "--json")) as unknown[])
    .length;
  const saved = before + 1;
  await signIn(page, world.laptop);
  await go(page, "Rules");

  const rules = page.getByRole("list", { name: "Rules in order" });
  const totals = page.getByTestId("preview-totals");
  const tests = page.getByRole("list", { name: "Rule tests" });
  await expect(rules.getByRole("listitem")).toHaveCount(2);
  await expect(page.getByText("1 of 1 pass")).toBeVisible();
  await expect(totals).toContainText("Backed up: 3 files");
  await expect(page.getByRole("tree", { name: "What the rules pick" })).toContainText("~/Documents/");
  await shot(page, info, "rules");

  // A new rule leaves the taxes out; the editor shows what it decides here
  // before it's added.
  await page.getByRole("button", { name: "Add rule" }).click();
  const editor = page.getByRole("dialog", { name: "New rule" });
  await editor.getByLabel("Name").fill("no taxes");
  await editor.getByText("Exclude", { exact: true }).click();
  await editor.getByLabel("Value 1").fill("~/Documents/taxes/**");
  await expect(editor.getByRole("region", { name: "Matches here" })).toContainText("~/Documents/taxes/");
  await shot(page, info, "rules-editor");
  await editor.getByRole("button", { name: "Add rule" }).click();
  await expect(editor).toBeHidden();

  // Staged, not saved: the preview follows it and the config is untouched.
  await expect(rules.getByRole("listitem")).toHaveCount(3);
  await expect(page.getByRole("region", { name: "Changes not saved" })).toBeVisible();
  await expect(totals).toContainText("Backed up: 2 files");
  await expect(totals).toContainText("left out: 1 file");
  expect(config()).toBe(original);
  await shot(page, info, "rules-unsaved");

  // Explaining a path uses the staged rules too.
  await page.getByLabel("Path to explain").fill("~/Documents/taxes/2025.pdf");
  await page.getByRole("button", { name: "Explain", exact: true }).click();
  await expect(page.getByTestId("explanation")).toContainText("no taxes");

  // Reviewing shows what changes per plan and in the file, then saves it.
  await page.getByRole("button", { name: "Review and save" }).click();
  const review = page.getByRole("dialog", { name: "Review changes" });
  await expect(review.getByTestId("delta-documents")).toContainText("1 file");
  await expect(review.getByRole("region", { name: "Config changes" })).toContainText('name   = "no taxes"');
  await review.getByLabel("Describe the change").fill("Leave the taxes out");
  await shot(page, info, "rules-review");
  await review.getByRole("button", { name: "Save" }).click();
  await expect(page.getByText(`Saved as change #${saved}`)).toBeVisible();
  await expect.poll(config).toContain('"glob:~/Documents/taxes/**"');
  await expect(page.getByTestId(`change-${saved}`)).toContainText("Leave the taxes out");

  // Moving a rule is staged too.
  await page.getByRole("button", { name: "Move no taxes up" }).click();
  await expect(page.getByTestId("rule-2")).toContainText("no taxes");
  await page.getByRole("button", { name: "Discard" }).click();
  await expect(page.getByTestId("rule-3")).toContainText("no taxes");

  // A rule test that would fail keeps the change from being saved.
  await page.getByRole("button", { name: "Actions for documents" }).click();
  await page.getByRole("menuitem", { name: "Edit…" }).click();
  const edit = page.getByRole("dialog", { name: "Edit documents" });
  await edit.getByRole("checkbox", { name: "usb-weekly" }).uncheck();
  await edit.getByRole("button", { name: "Apply" }).click();
  await expect(tests.getByText("Would fail")).toBeVisible();
  await expect(page.getByText("1 test would fail")).toBeVisible();
  await page.getByRole("button", { name: "Review and save" }).click();
  await expect(review.getByText("These tests would fail, so this can't be saved")).toBeVisible();
  await expect(review.getByRole("button", { name: "Save" })).toBeDisabled();
  await shot(page, info, "rules-review-blocked");
  await review.getByRole("button", { name: "Keep editing" }).click();
  await page.getByRole("button", { name: "Discard" }).click();
  await expect(tests.getByText("Passes")).toBeVisible();

  // Undo puts the config back as it was, and is itself a change.
  await page.getByTestId(`change-${saved}`).getByRole("button", { name: "Go back" }).click();
  const undo = page.getByRole("dialog", { name: `Go back to before #${saved}?` });
  await undo.getByRole("button", { name: "Go back" }).click();
  await expect(undo).toBeHidden();
  await expect.poll(config).toBe(original);
  await expect(rules.getByRole("listitem")).toHaveCount(2);
  await expect(page.getByTestId(`change-${saved + 1}`)).toBeVisible();
  await expect(page.getByTestId("explanation")).not.toContainText("no taxes");
  await expect(totals).toContainText("Backed up: 3 files");
  await shot(page, info, "rules-history");
});

test("rules: none yet, loading and unreachable", async ({ page, world, signIn }, info) => {
  await signIn(page, world.laptop);
  await page.route("**/api/request", async (route) => {
    const body = route.request().postDataJSON() as { request: { request: string } };
    if (body.request.request === "config_show") {
      const response = await route.fetch();
      const json = (await response.json()) as {
        done: { files: { path: string; text: string }[] };
      };
      for (const file of json.done.files) {
        file.text = file.text.replace(/\[\[(rule|test)\]\][\s\S]*$/, "");
      }
      await route.fulfill({ response, json });
    } else {
      await route.fallback();
    }
  });
  await page.goto(new URL("/rules", page.url()).toString());
  await expect(page.getByText("No rules yet")).toBeVisible();
  await shot(page, info, "rules-empty");

  await page.unroute("**/api/request");
  await page.route("**/api/request", () => {
    // Never answered.
  });
  await page.reload();
  await expect(page.getByLabel("Loading").first()).toBeVisible();
  await page.screenshot({ path: `screenshots/${info.project.name}/rules-loading.png` });

  await page.unroute("**/api/request");
  await page.route("**/api/request", (route) => route.abort("connectionrefused"));
  await page.reload();
  await expect(page.getByText("Can't reach sietch").first()).toBeVisible();
  await shot(page, info, "rules-error");
});
