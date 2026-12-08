import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import AxeBuilder from "@axe-core/playwright";
import { expect, type Page, test } from "@playwright/test";

const daemon = resolve("../../target/release", process.platform === "win32" ? "fmsd.exe" : "fmsd");

async function reviewFeeder(page: Page, args: string[], inspect: (base: string) => Promise<void>) {
  const token = "feeder-review";
  const server = spawn(daemon, ["serve", ...args, "--port", "0"], {
    env: { ...process.env, FMS_REVIEW_TOKEN: token },
    stdio: ["ignore", "ignore", "pipe"],
  });
  const stopped = once(server, "exit");
  try {
    const first = await createInterface({ input: server.stderr })[Symbol.asyncIterator]().next();
    const base = first.value?.match(/http:\/\/127\.0\.0\.1:\d+/)?.[0];
    if (!base) throw Error("Review desk did not announce its URL");
    await page.setExtraHTTPHeaders({ Authorization: `Bearer ${token}` });
    await page.setViewportSize({ width: 320, height: 820 });
    await inspect(base);
  } finally {
    server.kill();
    await stopped;
  }
}

test("locate the recorded voltage decision on its pinned feeder", async ({ page }, testInfo) => {
  const bundle = testInfo.outputPath("west.json");
  const example = spawnSync(daemon, ["example", "voltage-drop", "--out", bundle], { encoding: "utf8" });
  expect(example.status, example.stderr).toBe(0);
  await reviewFeeder(page, ["--bundle", bundle], async (base) => {
    await page.goto(`${base}/incidents?q=west-end`);
    await page.getByRole("link", { name: /Power limit.*ems-west/i }).click();
    const evidence = page.getByRole("region", { name: "Command evidence" });
    await expect(evidence).toContainText("Estimated voltage");
    await expect(evidence).toContainText("p.u. (1 SD)");
    await expect(evidence).toContainText("Protected floor");
    const link = evidence.getByRole("link", { name: "Locate west-end on the feeder" });
    const url = new URL((await link.getAttribute("href")) ?? "", base);
    expect(url.searchParams.get("head")).toMatch(/^[0-9a-f]{64}$/);
    expect(url.searchParams.get("input")).toMatch(/^[0-9a-f]{64}$/);
    await link.focus();
    await page.keyboard.press("Enter");
    await expect(page.locator(".station h3")).toHaveText("west-end");
    await expect(page.locator(".station")).toContainText("Supplied by L-west");
    expect(await page.evaluate(() => document.body.scrollWidth <= innerWidth)).toBe(true);
    // A topology from another export cannot resolve this evidence link.
    url.searchParams.set("input", "0".repeat(64));
    await page.goto(url.href);
    await expect(page.getByRole("alert")).toContainText("the feeder export differs");
    await expect(page.locator(".station")).toHaveCount(0);
  });
});

test("preserve an unrecorded voltage location in a historic evidence log", async ({ page }) => {
  const file = "../../services/fmsd/tests/fixtures/legacy-voltage.jsonl";
  const head = "3153e5bda327455054165428fd83231318bcee2453fa0654d63eaef154676db0";
  await reviewFeeder(page, ["--log", file, "--expect-head", head], async (base) => {
    await page.goto(`${base}/incidents?q=ems-west`);
    await page.getByRole("link", { name: /Power limit.*ems-west/i }).click();
    const evidence = page.getByRole("region", { name: "Command evidence" });
    await expect(evidence.getByText("Node unrecorded")).toBeVisible();
    await expect(evidence).toContainText("p.u. (1 SD)");
    await expect(evidence).toContainText("Recorded limit");
    await expect(page.getByText("Limit recorded", { exact: true })).toBeVisible();
    await expect(evidence.getByRole("link", { name: /on the feeder/ })).toHaveCount(0);
  });
});

test("review an imported CIM feeder by name and stable equipment ID", async ({ page }, testInfo) => {
  const model = testInfo.outputPath("elm.xml");
  const bindings = testInfo.outputPath("bindings.json");
  const bundle = testInfo.outputPath("elm.json");
  function runCommand(args: string[]) {
    const run = spawnSync(daemon, args, { encoding: "utf8" });
    expect(run.status, `${run.stdout}${run.stderr}`).toBe(0);
  }
  runCommand(["example", "cim-feeder", "--out", model]);
  runCommand(["example", "cim-bindings", "--out", bindings]);
  // Operator registries can reuse a display name on different branches.
  await writeFile(model, (await readFile(model, "utf8")).replace("Mill cable", "Orchard cable"));
  runCommand(["import-cim", "--model", model, "--bindings", bindings, "--out", bundle]);
  const orchardLine = "f3e5e407-da87-429a-b673-000000000006";
  const orchardNode = "f3e5e407-da87-429a-b673-000000000003";
  await reviewFeeder(page, ["--bundle", bundle], async (base) => {
    await page.goto(base);
    await expect(page.getByRole("heading", { name: "Elm transformer" })).toBeVisible();
    await expect(page.getByText("Commissioning model · no observations")).toBeVisible();
    await expect(page.getByRole("link", { name: /View active power trend/ })).toHaveCount(0);
    await expect(page.getByRole("alert")).toHaveCount(0);
    await expect(page.getByText("250 kW rating · Bus Elm LV bus")).toBeVisible();
    const query = page.getByLabel("Find a line or node");
    await query.fill("orchard cable");
    const matches = page.getByRole("search").getByRole("link");
    await expect(matches).toHaveCount(2);
    await query.press("Enter");
    await expect(matches.first()).toBeFocused();
    await query.fill("orchard junction");
    await query.press("Enter");
    await expect(page).toHaveURL(new RegExp(orchardNode));
    await expect(page.locator(".station h3")).toHaveText("Orchard junction");
    const details = page.getByRole("complementary", { name: "Selected node" });
    await expect(details).toContainText(orchardLine);
    await expect(details).toContainText(orchardNode);
    await expect(details).toContainText("90 kW");
    await details.getByText("Supply path from Elm transformer").click();
    await details.getByRole("link", { name: "Elm transformer · Elm LV bus" }).click();
    await query.fill(orchardLine);
    await query.press("Enter");
    await expect(page.locator(".station h3")).toHaveText("Orchard junction");
    expect(await page.evaluate(() => document.body.scrollWidth <= innerWidth)).toBe(true);
    await page.getByRole("link", { name: "Master data", exact: true }).click();
    await expect(page.getByText("0 premises · 0 installed devices")).toBeVisible();
  });
});

test("navigate a full-size feeder export by branch, asset and supply path", async ({ page }) => {
  const dir = await mkdtemp(join(tmpdir(), "fms-topology-"));
  const bundlePath = join(dir, "feeder.json");
  const bundle = JSON.parse(await readFile("../../crates/fms-adapters/fixtures/mixed-feeder.json", "utf8"));
  const id = (n: number) => `Node ${n}`;
  // Sixteen departures, a long main branch and a lateral at node 17.
  bundle.grid.lines = Array.from({ length: 256 }, (_, index) => {
    const n = index + 1;
    const parent = n <= 16 ? "bus" : id(n === 17 ? 1 : n === 256 ? 17 : n - 1);
    return { id: `Cable ${n}`, from: parent, to: id(n), rating: 60, r_ohm: 0.001 };
  }).reverse();
  bundle.connections = Array.from({ length: 128 }, (_, i) => ({
    ...bundle.connections[0],
    id: `House ${i}`,
    node: i === 127 ? id(255) : id(i + 1),
    devices: [],
    targets: [],
  }));
  bundle.rows = bundle.rows.filter((r: { event: { kind: string } }) => r.event.kind === "tick").slice(0, 1);
  const token = "topology-review";
  try {
    await writeFile(bundlePath, JSON.stringify(bundle));
    const server = spawn(
      resolve("../../target/release", process.platform === "win32" ? "fmsd.exe" : "fmsd"),
      ["serve", "--bundle", bundlePath, "--port", "0"],
      { env: { ...process.env, FMS_REVIEW_TOKEN: token }, stdio: ["ignore", "ignore", "pipe"] },
    );
    const stopped = once(server, "exit");
    try {
      const reader = createInterface({ input: server.stderr });
      const first = await reader[Symbol.asyncIterator]().next();
      const url = first.value?.match(/http:\/\/127\.0\.0\.1:\d+/)?.[0];
      if (!url) throw Error(`Failed to load full-size export: ${first.value}`);
      await page.setExtraHTTPHeaders({ Authorization: `Bearer ${token}` });
      await page.setViewportSize({ width: 320, height: 820 });
      await page.goto(url);
      await expect(page.getByText("256 line sections · 257 nodes · 0.4 kV")).toBeVisible();
      const outgoing = page.getByRole("list", { name: "Outgoing lines" });
      await expect(outgoing.getByRole("link")).toHaveCount(8);
      await page.getByRole("button", { name: "Show 8 more of 16 outgoing lines" }).click();
      const trunk = outgoing.getByRole("link", { name: /Cable 1 bus → Node 1 / });
      await expect(trunk).toContainText("241 sections · 113 premises");
      await trunk.click();
      const search = page.getByLabel("Find a line or node");
      await search.fill("absent");
      await expect(page.getByText("No matching asset.")).toBeVisible();
      await search.fill("Cable");
      await expect(page.getByText("Showing 8 of 256 matches.", { exact: false })).toBeVisible();
      await search.fill("cable 255");
      await search.press("Enter");
      await expect(page.locator(".station h3")).toBeFocused();
      await expect(page.locator(".station h3")).toHaveText("Node 255");
      await expect(page.locator("figcaption")).toHaveText("240 sections from T1");
      await page.reload();
      await page.getByText("Supply path from T1").click();
      const route = page.locator(".supply-path");
      await expect(route.getByRole("link")).toHaveCount(241);
      await route.getByRole("link", { name: "Cable 17 → Node 17", exact: true }).click();
      await expect(outgoing.getByRole("link")).toHaveCount(2);
      await expect(outgoing.getByRole("link", { name: /Cable 256/ })).toContainText("1 section · 0 premises");
      await page.goBack();
      await page.getByRole("link", { name: /View premises at this node/ }).click();
      await expect(page.locator(".site-card summary")).toContainText("House 127");
      await page.locator(".site-card summary").click();
      await page.getByRole("link", { name: "Locate Node 255 on the feeder →" }).click();
      await expect(page.locator(".station h3")).toHaveText("Node 255");
      expect(await page.evaluate(() => document.body.scrollWidth <= innerWidth)).toBe(true);
      expect(
        (await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa"]).analyze()).violations.map(
          (v) => v.id,
        ),
      ).toEqual([]);
    } finally {
      server.kill();
      await stopped;
    }
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});
