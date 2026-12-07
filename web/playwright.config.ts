import { defineConfig, devices } from "@playwright/test";

// Every page is driven in light, dark and at phone width, against real
// daemons (tests/world.ts). Each project gets its own world, so what one
// changes doesn't leak into another.
export default defineConfig({
  testDir: "tests",
  timeout: 60_000,
  expect: { timeout: 15_000 },
  fullyParallel: false,
  workers: 1,
  reporter: process.env.CI ? [["list"], ["html", { open: "never" }]] : "list",
  use: {
    trace: "off",
    screenshot: "only-on-failure",
    launchOptions: process.env.PW_CHROMIUM ? { executablePath: process.env.PW_CHROMIUM } : {},
  },
  projects: [
    {
      name: "light",
      use: { ...devices["Desktop Chrome"], colorScheme: "light", viewport: { width: 1280, height: 860 } },
    },
    {
      name: "dark",
      use: { ...devices["Desktop Chrome"], colorScheme: "dark", viewport: { width: 1280, height: 860 } },
    },
    {
      name: "phone",
      use: { ...devices["Pixel 7"], colorScheme: "light" },
    },
  ],
});
