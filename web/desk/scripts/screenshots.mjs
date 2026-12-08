// Regenerate the desk screenshots in site/static/images from the bundled demos.
// Run `npm run screenshots` after `cargo build --release -p fmsd -p fms-lab`.
import { spawn, spawnSync } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { chromium } from "@playwright/test";

const root = resolve(import.meta.dirname, "../../..");
const fmsd = join(root, "target/release/fmsd");
const lab = join(root, "target/release/fms-lab");
const out = join(root, "site/static/images");
const viewport = { width: 1280, height: 900 };

/** Start a process and resolve with the first URL its stderr announces. */
function serve(cmd, args, env, pattern = /(http:\/\/127\.0\.0\.1:\d+)/) {
  const proc = spawn(cmd, args, { env: { ...process.env, ...env }, stdio: ["ignore", "ignore", "pipe"] });
  return new Promise((done, fail) => {
    const lines = createInterface({ input: proc.stderr });
    lines.on("line", (line) => {
      const m = line.match(pattern);
      if (m) done({ proc, url: m[1] });
    });
    proc.on("exit", (code) => fail(new Error(`${cmd} ${args.join(" ")} exited with ${code}`)));
  });
}

async function shot(browser, url, file, { path = "/", credentials, wait, action } = {}) {
  const context = await browser.newContext({
    viewport,
    deviceScaleFactor: 1,
    httpCredentials: credentials,
    colorScheme: "light",
  });
  const page = await context.newPage();
  await page.goto(new URL(path, url).href);
  await page.waitForLoadState("networkidle");
  if (wait) await page.getByText(wait, { exact: false }).first().waitFor({ timeout: 20000 });
  if (action) await action(page);
  await page.screenshot({ path: join(out, file) });
  await context.close();
  console.log(`✓ ${file}`);
}

const browser = await chromium.launch();
const stop = [];
try {
  // The incident register searched to H405c, as the operator guide describes it.
  const outage = await serve(fmsd, ["serve", "--demo", "channel-outage", "--port", "0"], {
    FMS_REVIEW_TOKEN: "",
  });
  stop.push(outage.proc);
  await shot(browser, outage.url, "operator-desk.png", {
    path: "/incidents?q=H405c",
    action: async (page) => {
      await page.getByRole("link", { name: /Power limit Confirmed H405c/i }).click();
      await page.getByText("Protected floor").first().waitFor();
    },
  });

  // Live telemetry over IEC 62351-3 from the lab station.
  const dir = mkdtempSync(join(tmpdir(), "fms-shots-"));
  for (const [kind, name] of [
    ["telemetry-model", "feeder.json"],
    ["telemetry-map", "map.json"],
  ]) {
    spawnSync(fmsd, ["example", kind, "--out", join(dir, name)], { stdio: "ignore" });
  }
  spawnSync(lab, ["iec104-identities", "--out", join(dir, "ids")], { stdio: "ignore" });
  const station = await serve(
    lab,
    ["iec104-station", "--port", "0", "--tls-dir", join(dir, "ids/station")],
    {},
    /(127\.0\.0\.1:\d+)/,
  );
  stop.push(station.proc);
  const token = "screenshot";
  const monitor = await serve(
    fmsd,
    [
      "monitor",
      "--model",
      join(dir, "feeder.json"),
      "--map",
      join(dir, "map.json"),
      "--station",
      station.url,
      "--tls-dir",
      join(dir, "ids/master"),
      "--tls-server-name",
      "station.localhost",
      "--capture",
      join(dir, "capture.json"),
      "--port",
      "0",
      "--tick-seconds",
      "1",
      "--ticks",
      "8",
    ],
    { FMS_REVIEW_TOKEN: token },
  );
  stop.push(monitor.proc);
  await shot(browser, monitor.url, "live-telemetry-tls.png", {
    path: "/telemetry",
    credentials: { username: "operator", password: token },
    wait: "IEC 62351-3 · TLS",
    action: (page) => page.getByText("Fresh").first().waitFor({ timeout: 20000 }),
  });
} finally {
  for (const p of stop) p.kill();
  await browser.close();
}
