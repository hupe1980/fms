// Regenerate the desk screenshots in site/static/images from the bundled demos.
// Run `npm run screenshots` after `cargo build --release -p fmsd -p fms-lab`.
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { chromium } from "@playwright/test";

const root = resolve(import.meta.dirname, "../../..");
const bin = process.env.FMS_BIN_DIR ?? join(root, "target/release");
const fmsd = join(bin, "fmsd");
const lab = join(bin, "fms-lab");
const out = join(root, "site/static/images");
const viewport = { width: 1440, height: 900 };
// Every picture is taken at this moment, so taking it again changes nothing but the design.
const now = Date.parse("2026-07-01T10:00:00Z");

/** The rehearsal runs today; the picture shows it at the fixed moment. */
const atFixedTime = (page) => {
  let shift;
  return page.route(/\/api\/v1\/(telemetry|trends|incidents)/, async (route) => {
    const response = await route.fetch();
    const body = await response.text();
    const { updated_at, source } = JSON.parse(body);
    shift ??= now - Date.parse(updated_at ?? source?.last_event);
    const moved = body.replace(/\d{4}-\d\d-\d\dT[\d:.]+Z/g, (at) =>
      new Date(Math.round((Date.parse(at) + (shift || 0)) / 1000) * 1000).toISOString().replace(".000", ""),
    );
    await route.fulfill({ response, body: moved });
  });
};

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

async function shot(browser, url, file, { path = "/", dark, credentials, wait, action, prepare, part } = {}) {
  const context = await browser.newContext({
    // A part taller than the window would scroll under the header.
    viewport: part ? { ...viewport, height: 1600 } : viewport,
    deviceScaleFactor: 1,
    httpCredentials: credentials,
    colorScheme: dark ? "dark" : "light",
    locale: "en-GB",
  });
  const page = await context.newPage();
  await page.clock.setFixedTime(now);
  if (prepare) await prepare(page);
  await page.goto(new URL(path, url).href);
  await page.waitForLoadState("networkidle");
  if (wait) await page.getByText(wait, { exact: false }).first().waitFor({ timeout: 20000 });
  if (action) await action(page);
  // Fields and rows are pictured at rest, not mid-focus or mid-transition.
  await page.waitForTimeout(500);
  await page.evaluate(() => document.activeElement?.blur());
  await (part ? part(page) : page).screenshot({ path: join(out, file) });
  await context.close();
  console.log(`✓ ${file}`);
}

const temp = mkdtempSync(join(tmpdir(), "fms-shots-"));
const token = "screenshot";
const credentials = { username: "operator", password: token };
const browser = await chromium.launch();
const stop = [];

function run(cmd, args) {
  const { status, stdout, stderr } = spawnSync(cmd, args, { encoding: "utf8" });
  if (status !== 0) throw new Error(`${cmd} ${args.join(" ")}: ${stderr}`);
  return stdout.trim();
}
/** Write one of the bundled examples and return where it lies. */
const example = (kind, name) => {
  const file = join(temp, name);
  run(fmsd, ["example", kind, "--out", file]);
  return file;
};
async function desk(args, secret = "") {
  const { proc, url } = await serve(fmsd, ["serve", ...args, "--port", "0"], { FMS_REVIEW_TOKEN: secret });
  stop.push(proc);
  return url;
}
const region = (name) => (page) => page.getByRole("region", { name });

try {
  const outage = await desk(["--demo", "channel-outage"]);
  await shot(browser, outage, "feeder-overview.png", { wait: "Feeder topology" });
  // The incident register searched to H304c, as the operator guide describes it.
  const incident = {
    path: "/incidents?q=H304c",
    action: async (page) => {
      await page.getByRole("link", { name: /Power limit Confirmed H304c/i }).click();
      await page.getByText("Protected floor").first().waitFor();
    },
  };
  await shot(browser, outage, "operator-desk.png", incident);
  await shot(browser, outage, "operator-desk-dark.png", { ...incident, dark: true });

  const trends = await desk(["--demo", "feeder-trends"]);
  await shot(browser, trends, "measurement-trend.png", {
    part: region("Measured trend"),
    action: async (page) => {
      const trend = region("Measured trend")(page);
      await trend.getByRole("combobox").selectOption({ label: "H1 · Premises · premises-meter" });
      const event = trend.getByRole("slider");
      await event.press("Home");
      while (!(await trend.locator(".trend-value").textContent()).startsWith("\u221211"))
        await event.press("ArrowRight");
    },
  });

  const partial = await desk(["--demo", "partial-delivery"]);
  const response = {
    part: region("Feeder response"),
    action: (page) => region("Feeder response")(page).getByRole("listitem").first().waitFor(),
  };
  await shot(browser, partial, "partial-delivery.png", { path: "/incidents", ...response });
  const restored = mkdtempSync(join(temp, "restored-"));
  const loop = run("python3", [
    join(root, "tests/msb_exchange.py"),
    fmsd,
    lab,
    "--desk-fixture",
    "restored",
    restored,
  ]);
  await shot(browser, await desk(["--log", loop], token), "feeder-response.png", {
    path: "/incidents?q=ems-1",
    credentials,
    prepare: atFixedTime,
    ...response,
  });

  const stations = example("stations", "stations.json");
  const north = await desk(["--demo", "--feeder", "N-01", "--stations", stations], token);
  await shot(browser, north, "station-directory.png", {
    path: "/stations",
    credentials,
    wait: "Outgoing 1",
  });

  const bundle = join(temp, "elm.json");
  run(fmsd, [
    "import-cim",
    "--model",
    example("cim-feeder", "elm.xml"),
    "--bindings",
    example("cim-bindings", "bindings.json"),
    "--out",
    bundle,
  ]);
  const openPath = async (page) => {
    await page.locator(".supply-path summary").click();
  };
  await shot(browser, await desk(["--bundle", bundle], token), "cim-feeder.png", {
    credentials,
    part: region("Feeder topology"),
    action: async (page) => {
      const find = page.getByLabel("Find a line or node");
      await find.fill("Orchard cable");
      await find.press("Enter");
      await openPath(page);
    },
  });

  // The benchmark network comes from the Python environment that `just venv` makes.
  const python = join(root, ".venv/bin/python");
  if (existsSync(python)) {
    const urban = join(temp, "simbench.json");
    run(python, [join(root, "scripts/simbench-feeder.py"), urban]);
    await shot(browser, await desk(["--bundle", urban], token), "simbench-topology.png", {
      credentials,
      part: region("Feeder topology"),
      action: async (page) => {
        const find = page.getByLabel("Find a line or node");
        await find.fill("bus 24");
        await find.press("Enter");
        await openPath(page);
      },
    });
  } else console.log("  simbench-topology.png kept: run `just venv` to retake it");

  const west = await desk(["--bundle", example("voltage-drop", "west.json")], token);
  await shot(browser, west, "voltage-location.png", {
    path: "/incidents?q=west-end",
    credentials,
    part: region("Command evidence"),
    action: async (page) => {
      await page
        .getByRole("link", { name: /Power limit.*ems-west/i })
        .first()
        .click();
    },
  });

  await shot(browser, await desk(["--demo", "plant-response"]), "plant-check.png", {
    path: "/plant-check",
    wait: "Plant response",
  });
  const checks = mkdtempSync(join(temp, "checks-"));
  run(fmsd, ["example", "plant-no-response", "--out", join(checks, "annual.json")]);
  run(fmsd, ["example", "plant-retest", "--out", join(checks, "retest.json")]);
  await shot(browser, await desk(["--plant-check-dir", checks], token), "plant-attempts.png", {
    path: "/plants?q=WO-2026-017",
    credentials,
    action: async (page) => {
      await page.getByRole("link", { name: /Linden solar park/ }).click();
      await page.getByRole("list", { name: "Recorded attempts" }).waitFor();
    },
  });

  // Live telemetry from the lab station: in plain text on loopback, then over IEC 62351-3.
  const model = example("telemetry-model", "feeder.json");
  const map = example("telemetry-map", "map.json");
  run(lab, ["iec104-identities", "--out", join(temp, "ids")]);
  for (const tls of [false, true]) {
    const station = await serve(
      lab,
      ["iec104-station", "--port", "0", ...(tls ? ["--tls-dir", join(temp, "ids/station")] : [])],
      {},
      /(127\.0\.0\.1:\d+)/,
    );
    stop.push(station.proc);
    const secure = ["--tls-dir", join(temp, "ids/master"), "--tls-server-name", "station.localhost"];
    const monitor = await serve(
      fmsd,
      [
        ...["monitor", "--model", model, "--map", map, "--station", station.url, ...(tls ? secure : [])],
        ...["--capture", join(temp, `capture-${tls}.json`)],
        ...["--port", "0", "--tick-seconds", "1", "--ticks", "12"],
      ],
      { FMS_REVIEW_TOKEN: token },
    );
    stop.push(monitor.proc);
    const live = { path: "/telemetry", credentials, prepare: atFixedTime };
    if (tls) {
      await shot(browser, monitor.url, "live-telemetry-tls.png", {
        ...live,
        wait: "IEC 62351-3 · TLS",
        action: (page) => page.getByText("Fresh").first().waitFor({ timeout: 20000 }),
      });
      continue;
    }
    await shot(browser, monitor.url, "live-telemetry.png", { ...live, wait: "Station disconnected" });
    await shot(browser, monitor.url, "proposal-evidence.png", {
      ...live,
      part: region("Proposed limits"),
      action: (page) => region("Proposed limits")(page).locator("summary").first().click(),
    });
  }
} finally {
  for (const p of stop) p.kill();
  await browser.close();
  rmSync(temp, { recursive: true, force: true });
}
