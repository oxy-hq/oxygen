import { defineConfig, devices } from "@playwright/test";

/**
 * The session recorder (`crates/custom-apps/api-serve/src/replay/`) run in a real
 * browser: `pnpm --filter oxy-web run test:recorder`, and the `recorder-browser`
 * job in ci.yaml.
 *
 * No `webServer` and no network. Each spec serves a fake app page and the
 * recorder script, assembled from `replay/script.rs`'s `RECORDER_PARTS` the way
 * the server serves it, through `page.route`, and reads every chunk the
 * recorder posts (tests/recorder/harness.ts). Clicks, focus, layout and
 * `isTrusted` are the browser's own, which is why these are not jsdom tests.
 *
 * `OXY_RECORDER_SRC=<dir>` points the harness at another copy of
 * `crates/custom-apps/api-serve/src` (for example origin/main's, extracted with
 * `git archive`), to show a new case failing on the recorder it fixes.
 */
export default defineConfig({
  testDir: "./tests/recorder",
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: 0,
  workers: process.env.CI ? 2 : undefined,
  reporter: process.env.CI ? [["list"], ["github"]] : "list",
  timeout: 60_000,
  use: {
    trace: "off",
    screenshot: "off",
    serviceWorkers: "block"
  },
  projects: [{ name: "chromium", use: { ...devices["Desktop Chrome"] } }]
});
