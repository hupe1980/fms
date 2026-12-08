import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { createInterface } from "node:readline";
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";

const scenarios = [
  ["plant-response", "Measured response", "Retrieved"],
  ["plant-no-response", "No measured response", "Retrieved"],
  ["plant-missing", "Incomplete evidence", "Unavailable"],
] as const;

for (const [scenario, outcome, retrieval] of scenarios) {
  test(`review the installed ${scenario} test and its original meter records`, async ({ page }) => {
    const daemon = resolve("../../target/release", process.platform === "win32" ? "fmsd.exe" : "fmsd");
    const server = spawn(daemon, ["serve", "--demo", scenario, "--port", "0"], {
      env: { ...process.env, FMS_REVIEW_TOKEN: "" },
      stdio: ["ignore", "ignore", "pipe"],
    });
    const stopped = once(server, "exit");
    try {
      const first = await createInterface({ input: server.stderr })[Symbol.asyncIterator]().next();
      const base = first.value?.match(/http:\/\/127\.0\.0\.1:\d+/)?.[0];
      if (!base) throw Error("Plant desk did not announce its URL");
      await page.setViewportSize({ width: 320, height: 820 });
      const reads = new Set<string>();
      page.on("request", (r) => {
        const path = new URL(r.url()).pathname;
        if (path.startsWith("/api/")) reads.add(path);
      });
      await page.goto(base);
      await expect(page).toHaveURL(`${base}/plant-check`);
      await expect(page.getByRole("heading", { name: "Linden solar park" })).toBeVisible();
      await expect(page.locator(".plant-result")).toContainText(outcome);
      await expect(page.locator(".plant-summary")).toContainText(`Actual feed-in retrieval${retrieval}`);
      const trace = page.getByRole("region", { name: "Plant response" });
      await expect(trace).toContainText("Before dispatch120 kW");
      const selector = trace.getByRole("combobox", { name: "Inspect timeline record" });
      await selector.selectOption({ label: "10:02:30 · Baseline reading" });
      await expect(trace.locator("[aria-live]")).toContainText("meter-2");
      await expect(trace.locator("[aria-live]")).toContainText("120 kW");
      const next = trace.getByRole("button", { name: "Next record" });
      await next.focus();
      await page.keyboard.press("Enter");
      await page.keyboard.press("Enter");
      await expect(trace.locator("[aria-live]")).toContainText("receipt-17");
      const records = trace.locator("summary");
      await records.focus();
      await page.keyboard.press("Enter");
      await expect(trace.getByRole("list")).toContainText("meter-4");
      await expect(trace.getByRole("list")).toContainText("setpoint-17");
      const readback = page.getByRole("region", { name: "Actual feed-in retrieval" });
      await expect(readback).toContainText("query-17");
      await expect(readback).toContainText(retrieval === "Retrieved" ? "reply-17" : "No reply recorded");
      await expect(page.getByRole("region", { name: "Operator determination" })).toContainText(
        "Synthetic operator A",
      );
      const scope = page.getByText("Case scope and source", { exact: true });
      await scope.focus();
      await page.keyboard.press("Enter");
      await expect(page.locator(".plant-scope")).toContainText("PV-17-POI");
      expect(await page.evaluate(() => document.body.scrollWidth <= innerWidth)).toBe(true);
      if (scenario === "plant-response") {
        const cases = page.getByRole("navigation", { name: "Compare demo cases" });
        for (const [name, label] of [
          ["No response", "No measured response"],
          ["Missing readings", "Incomplete evidence"],
          ["Measured response", "Measured response"],
        ]) {
          const link = cases.getByRole("link", { name, exact: true });
          await link.focus();
          await page.keyboard.press("Enter");
          await expect(page.locator(".plant-result")).toContainText(label);
          await expect(link).toHaveAttribute("aria-current", "page");
        }
        await page.goBack();
        await expect(page.locator(".plant-result")).toContainText("Incomplete evidence");
        await page.goForward();
        await expect(page.locator(".plant-result")).toContainText("Measured response");
        const audit = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa"]).analyze();
        expect(audit.violations.map((v) => v.id)).toEqual([]);
        await page.getByRole("button", { name: "Copy case link" }).click();
        const pinned = await page.evaluate(() => navigator.clipboard.readText());
        expect(pinned).toMatch(/\/plant-check\?plant=PV-17&demo=response&sha256=[0-9a-f]{64}$/);
        await page.goto(pinned);
        await expect(page.getByRole("heading", { name: "Linden solar park" })).toBeVisible();
        const replacement = new URL(pinned);
        replacement.searchParams.set("sha256", "0".repeat(64));
        await page.goto(replacement.href);
        await expect(page.getByRole("alert")).toContainText("original case");
        await expect(page.getByText("Linden solar park")).toHaveCount(0);
        const requested: string[] = [];
        page.on("request", (r) => requested.push(new URL(r.url()).pathname));
        await page.goto(`${base}/plant-check?sha256=broken`);
        await expect(page.getByRole("heading", { name: "Invalid case link" })).toBeVisible();
        expect(requested).not.toContain("/api/v1/plant-check");
      } else if (scenario === "plant-missing") {
        const retrievalText = page.locator(".plant-summary").getByText("Unavailable", { exact: true });
        expect(
          await retrievalText.evaluate((node) => {
            const word = document.createRange();
            word.selectNodeContents(node);
            return word.getClientRects().length;
          }),
        ).toBe(1);
        await expect(trace).toContainText("In assessment windowUnavailable");
        await expect(trace.locator(".plant-plot circle")).toHaveCount(3);
        await expect(trace.locator(".plant-plot .trend-gap")).toHaveCount(3);
      }
      // The header asks who is signed in; everything else read is the plant check itself.
      expect([...reads].sort()).toEqual(["/api/v1/plant-check", "/api/v1/plants", "/api/v1/session"]);
    } finally {
      server.kill();
      await stopped;
    }
  });
}

test("choose a plant from the feeder and hand off a battery check by keyboard", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 820 });
  await page.goto(process.env.FMS_DEMO_URL ?? "");
  const nav = page.getByRole("navigation", { name: "Operator workspace" });
  const evidenceReads: string[] = [];
  page.on("request", (req) => {
    if (new URL(req.url()).pathname === "/api/v1/plant-check") evidenceReads.push(req.url());
  });
  await nav.getByRole("link", { name: "Plant reviews" }).press("Enter");
  await expect(page).toHaveTitle("Plant reviews · FMS");
  const list = page.getByRole("navigation", { name: "Available plants" });
  const search = list.getByRole("searchbox", { name: "Find a plant" });
  await expect(search).toBeFocused();
  await expect(list.getByRole("link")).toHaveCount(2);
  expect(evidenceReads).toHaveLength(0);
  await search.fill("absent plant");
  await expect(list.getByRole("status")).toHaveText("No matching plants");
  await list.getByRole("button", { name: "Clear search" }).click();
  await expect(search).toBeFocused();
  for (const q of ["hAFEN", "04", "storage"]) {
    await search.fill(q);
    await expect(list.getByRole("link")).toHaveCount(1);
    await expect(list.getByRole("link")).toContainText("Hafen battery");
  }
  const audit = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa"]).analyze();
  expect(audit.violations.map((v) => v.id)).toEqual([]);
  expect(await page.evaluate(() => document.body.scrollWidth <= innerWidth)).toBe(true);
  await search.fill("BESS-04");
  await expect(list.getByRole("link", { name: /Hafen battery/ })).toBeVisible();
  await page.keyboard.press("Tab");
  await expect(list.getByRole("link")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("heading", { name: "Hafen battery" })).toBeVisible();
  await expect(page.locator(".plant-summary")).toContainText("Charging setpoint−80 kW");
  await expect(page.getByRole("navigation", { name: "Compare demo cases" })).toHaveCount(0);
  await page.getByRole("button", { name: "Copy case link" }).click();
  const pinned = await page.evaluate(() => navigator.clipboard.readText());
  expect(pinned).toMatch(/plant=BESS-04&demo=response&sha256=[0-9a-f]{64}$/);
  await page.goBack();
  await expect(search).toHaveValue("BESS-04");
  await expect(list.getByRole("link", { name: /Hafen battery/ })).toBeFocused();
  await page.getByRole("link", { name: /Network overview · A & B/ }).press("Enter");
  await expect(page).toHaveTitle("Network overview · A & B <Nord> · FMS");
  await page.goto(pinned);
  await expect(page.getByRole("heading", { name: "Hafen battery" })).toBeVisible();
  await expect(page).toHaveTitle(/Hafen battery.*FMS/);
  const chooser = page.locator(".plant-directory > summary");
  await chooser.press("Enter");
  await search.focus();
  await search.press("Escape");
  await expect(chooser).toBeFocused();
  const wrong = new URL(pinned);
  wrong.searchParams.set("plant", "PV-17");
  await page.goto(wrong.href);
  await expect(page.getByRole("alert")).toContainText("original case");
  await expect(page.locator(".plant-directory")).toHaveCount(0);
  await page.goto(`${wrong.origin}/plant-check?plant=absent`);
  await expect(page.getByRole("heading", { name: "Plant review unavailable" })).toBeVisible();
  await expect(list.getByRole("link", { name: /Hafen battery/ })).toBeVisible();
});

test("reopen a private plant when two plants share a name", async ({ browser }) => {
  const folder = await mkdtemp(resolve(tmpdir(), "fms-plant-picker-"));
  const source = resolve("../../services/fmsd/fixtures/plant-check/response.json");
  const copy = resolve(folder, "plant.json");
  const id = "PV & B/07";
  const evidence = JSON.parse(await readFile(source, "utf8"));
  evidence.plant.id = id;
  evidence.instruction.plant_id = id;
  await writeFile(copy, JSON.stringify(evidence));
  const daemon = resolve("../../target/release", process.platform === "win32" ? "fmsd.exe" : "fmsd");
  const server = spawn(daemon, ["serve", "--plant-check", source, "--plant-check", copy, "--port", "0"], {
    env: { ...process.env, FMS_REVIEW_TOKEN: "chooser-test" },
    stdio: ["ignore", "ignore", "pipe"],
  });
  const stopped = once(server, "exit");
  const context = await browser.newContext({
    httpCredentials: { username: "operator", password: "chooser-test" },
    permissions: ["clipboard-read", "clipboard-write"],
  });
  try {
    const line = await createInterface({ input: server.stderr })[Symbol.asyncIterator]().next();
    const base = line.value?.match(/http:\/\/127\.0\.0\.1:\d+/)?.[0];
    if (!base) throw Error("Private plant desk did not announce its URL");
    const page = await context.newPage();
    await page.goto(base);
    await page.locator(".plant-directory > summary").click();
    const plants = page.getByRole("navigation", { name: "Available plants" });
    await expect(plants.getByRole("link", { name: /Linden solar park/ })).toHaveCount(2);
    await plants.getByRole("searchbox").fill(id);
    await plants.getByRole("link").click();
    await expect(page.locator(".plant-mast")).toContainText(id);
    await expect(page.getByRole("navigation", { name: "Compare demo cases" })).toHaveCount(0);
    await page.getByRole("button", { name: "Copy case link" }).click();
    const link = new URL(await page.evaluate(() => navigator.clipboard.readText()));
    expect(link.searchParams.get("plant")).toBe(id);
    expect(link.searchParams.has("demo")).toBe(false);
    expect(link.searchParams.get("attempt")).toBe(evidence.id);
    expect(link.searchParams.get("sha256")).toMatch(/^[0-9a-f]{64}$/);
    await page.goto(link.href);
    await expect(page.locator(".plant-mast")).toContainText(id);
  } finally {
    await context.close();
    server.kill();
    await stopped;
    await rm(folder, { recursive: true, force: true });
  }
});
