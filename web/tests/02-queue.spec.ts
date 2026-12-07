import { expect, shot, test } from "./fixtures";

test("the queue is ordered with arrows and the position menu", async ({ page, world, signIn }, info) => {
  await signIn(page, world.laptop);
  await page.getByRole("link", { name: "Queue" }).first().click();
  await page.getByRole("button", { name: "Pause" }).click();
  await expect(page.getByText("The queue is paused")).toBeVisible();

  world.laptop.sietch("run", "documents");
  world.laptop.sietch("run", "videos");
  const waiting = page.getByRole("region", { name: "Waiting" });
  await expect(waiting.getByText("Back up videos", { exact: true })).toBeVisible();
  const titles = () => waiting.locator(".item-title").allTextContents();
  expect(await titles()).toEqual(["Back up documents", "Back up videos"]);
  await expect(waiting.getByRole("button", { name: "Move Back up documents up" })).toBeDisabled();

  await waiting.getByRole("button", { name: "Move Back up videos up" }).click();
  await expect.poll(titles).toEqual(["Back up videos", "Back up documents"]);

  // The position menu: priority for this job only.
  await waiting.getByRole("button", { name: "Position of Back up documents" }).click();
  await page.getByRole("menuitemradio", { name: "Urgent" }).click();
  await expect(waiting.getByText("urgent · raised from normal")).toBeVisible();
  await expect.poll(titles).toEqual(["Back up documents", "Back up videos"]);
  await shot(page, info, "queue-paused");

  await waiting.getByRole("button", { name: "Cancel Back up documents" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Cancel job" }).click();
  await expect(waiting.getByText("Back up documents", { exact: true })).toHaveCount(0);
  const finished = page.getByRole("region", { name: "Finished" });
  await expect(finished.getByText("Cancelled").first()).toBeVisible();

  // Resumed, the big backup runs, with progress as it goes.
  await page.getByRole("button", { name: "Resume" }).click();
  const running = page.getByRole("region", { name: "Running" });
  await expect(running.getByText("Back up videos", { exact: true })).toBeVisible();
  await expect(running.getByText(/\d+ files? · [\d.]+ (B|KiB|MiB) read/)).toBeVisible();
  await shot(page, info, "queue-running");
  await running.getByRole("button", { name: "Cancel Back up videos" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Cancel job" }).click();
  await expect(running.getByText("Nothing is running.")).toBeVisible();

  // A failed job can be retried.
  await expect(finished.getByText("Failed").first()).toBeVisible();
  await expect(finished.getByRole("button", { name: "Retry" }).first()).toBeVisible();
  await shot(page, info, "queue");
});
