import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "./tests",
  use: { permissions: ["clipboard-read", "clipboard-write"] },
  webServer: [
    {
      command: "cargo run --release --quiet --locked -p fmsd -- serve --demo partial-delivery --port 0",
      timeout: 180000,
      wait: { stderr: /workspace at (?<fms_partial_url>http:\/\/127\.0\.0\.1:\d+)\// },
      env: { FMS_REVIEW_TOKEN: "" },
    },
    {
      command:
        'cargo run --release --quiet --locked -p fmsd -- serve --demo --feeder "A & B <Nord>" --port 0',
      timeout: 180000,
      wait: { stderr: /workspace at (?<fms_demo_url>http:\/\/127\.0\.0\.1:\d+)\// },
      env: { FMS_REVIEW_TOKEN: "" },
    },
    {
      command:
        "cargo run --release --quiet --locked -p fmsd -- serve --bundle ../../crates/fms-adapters/fixtures/mixed-feeder.json --port 0",
      timeout: 180000,
      wait: { stderr: /workspace at (?<fms_export_url>http:\/\/127\.0\.0\.1:\d+)\// },
      env: { FMS_REVIEW_TOKEN: "local-browser-test" },
    },
    {
      command:
        "cargo run --release --quiet --locked -p fmsd -- serve --demo --identity-header X-Forwarded-User --port 0",
      timeout: 180000,
      wait: { stderr: /workspace at (?<fms_named_url>http:\/\/127\.0\.0\.1:\d+)\// },
      env: { FMS_REVIEW_TOKEN: "named-browser-test" },
    },
  ],
});
