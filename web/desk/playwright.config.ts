import { defineConfig } from "@playwright/test";
import { fmsd } from "./tests/setup";

/** One built desk, its address handed to the tests as an environment variable. */
const desk = (variable: string, args: string, token = "") => ({
  command: `"${fmsd}" serve ${args} --port 0`,
  timeout: 60_000,
  wait: { stderr: new RegExp(`workspace at (?<${variable}>http:\\/\\/127\\.0\\.0\\.1:\\d+)\\/`) },
  env: { FMS_REVIEW_TOKEN: token },
});

export default defineConfig({
  testDir: "./tests",
  workers: process.env.CI ? undefined : 4,
  use: { locale: "en-US", permissions: ["clipboard-read", "clipboard-write"] },
  webServer: [
    desk("fms_partial_url", "--demo partial-delivery"),
    desk("fms_demo_url", '--demo --feeder "A & B <Nord>"'),
    desk("fms_trend_url", "--demo feeder-trends"),
    desk(
      "fms_export_url",
      "--bundle ../../crates/fms-adapters/fixtures/mixed-feeder.json",
      "local-browser-test",
    ),
    desk("fms_named_url", "--demo --identity-header X-Forwarded-User", "named-browser-test"),
    {
      command: "npx vite --port 5199",
      timeout: 60_000,
      wait: { stdout: /(?<fms_gallery_url>http:\/\/127\.0\.0\.1:\d+)\// },
      env: { NO_COLOR: "1", FORCE_COLOR: "0" },
    },
  ],
});
