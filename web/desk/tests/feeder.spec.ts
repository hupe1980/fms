import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";

test("walk the demo network to its premises on a small screen", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 820 });
  await page.goto(process.env.FMS_DEMO_URL ?? "");
  await expect(page.getByRole("heading", { name: "Feeder topology" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Recorded incidents" })).toBeVisible();
  const branch = page.getByRole("link", { name: /L1-01.*B1N01/ });
  await branch.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("complementary", { name: "Selected node" })).toContainText("B1N01");
  await page.getByRole("link", { name: /View premises at this node/ }).click();
  await expect(page.locator(".site-card").first()).toContainText("H101a");
  await page.reload();
  await expect(page.getByText("Show all nodes")).toBeVisible();
  const check = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa"]).analyze();
  expect(check.violations.map((v) => v.id)).toEqual([]);
  expect(await page.evaluate(() => document.body.scrollWidth <= innerWidth)).toBe(true);
});

test.describe("private feeder model", () => {
  test.use({
    baseURL: process.env.FMS_EXPORT_URL,
    httpCredentials: { username: "operator", password: "local-browser-test" },
  });
  test("find installed equipment by SR-ID and inspect the effective rule profile", async ({ page }) => {
    await page.goto("/master-data");
    await page.getByLabel("Search master data").fill("c1137355923");
    await page.getByRole("button", { name: "Search" }).click();
    await page.locator(".site-card summary").click();
    await expect(page.locator(".site-inside")).toContainText("WB-b · wallbox · 7 kW");
    await expect(page.locator(".site-inside")).toContainText("ems-1 · EMS · C1137355923");
    await page.getByRole("link", { name: "Find incidents for H1 →" }).click();
    await expect(page.getByRole("link", { name: /Power limit.*bay-1/i })).toBeVisible();
    await page.getByRole("navigation", { name: "Operator workspace" }).getByText("Configuration").click();
    await expect(page.getByText("north-v1")).toBeVisible();
    await expect(page.getByText("mixed-v1")).toBeVisible();
    await expect(page.getByText("bk6-22-300/netzorientiert")).toBeVisible();
    await page.reload();
    await expect(page.getByRole("heading", { name: "Decision settings" })).toBeVisible();
  });
});

test("investigate the packaged partial-delivery replay from its feeder overview", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 820 });
  await page.goto(process.env.FMS_PARTIAL_URL ?? "");
  await expect(page.getByText("Recorded demo · synthetic partial delivery")).toBeVisible();
  const investigation = page.getByRole("link", { name: "Investigate partial delivery" });
  await investigation.focus();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/\/incidents\/[a-f0-9]{64}\?head=[a-f0-9]{64}&input=log$/);
  const timeline = page.getByRole("region", { name: "Feeder response" });
  await expect(timeline.getByRole("listitem")).toHaveCount(2);
  await expect(timeline.getByRole("listitem").last()).toContainText("30.2 kW");
  for (const [target, result] of [
    ["ems-1", "refusal"],
    ["ems-2", "success"],
  ]) {
    const reply = timeline
      .getByRole("listitem")
      .first()
      .locator(".response-target")
      .filter({ hasText: target })
      .getByRole("link", { name: new RegExp(`Peer reported ${result}`) });
    await reply.focus();
    await page.keyboard.press("Enter");
    await expect(page.locator("pre")).toContainText(`"connection": "${target}"`);
    await expect(page.locator("pre")).toContainText(
      result === "refusal" ? "reported-failure" : "reported-success",
    );
    await page.goBack();
  }
  expect(await page.evaluate(() => document.body.scrollWidth <= innerWidth)).toBe(true);
  const nav = page.getByRole("navigation", { name: "Operator workspace" });
  await nav.getByText("Master data").click();
  await page.getByLabel("Search master data").fill("C1137355949");
  await page.getByRole("button", { name: "Search" }).click();
  await page.locator(".site-card summary").click();
  await expect(page.locator(".site-inside")).toContainText("ems-2 · EMS · C1137355949");
  await nav.getByText("Configuration").click();
  await expect(page.getByText("development/two-target-feeder-loop")).toBeVisible();
  await expect(page.getByText("100% of targets")).toBeVisible();
});

test("resume an inspected recorded meter row after Back and reload, scoped to this replay", async ({
  page,
}) => {
  const proc = spawn(
    resolve("../../target/release/fmsd"),
    ["serve", "--demo", "feeder-trends", "--port", "0"],
    {
      env: { ...process.env, FMS_REVIEW_TOKEN: "" },
      stdio: ["ignore", "ignore", "pipe"],
    },
  );
  const stopped = once(proc, "exit");
  try {
    const first = await createInterface({ input: proc.stderr })[Symbol.asyncIterator]().next();
    const base = first.value?.match(/http:\/\/127\.0\.0\.1:\d+/)?.[0];
    if (!base) throw Error("Trend rehearsal did not announce its desk");
    await page.goto(base);
    const trends = page.getByRole("region", { name: "Active power trend" });
    const source = trends.getByRole("combobox", { name: "Measurement channel" });
    const historyLength = await page.evaluate(() => window.history.length);
    await source.selectOption({ label: "H1 · Premises · premises-meter" });
    const event = trends.getByRole("slider", { name: "Inspect event" });
    await expect(event).toHaveAttribute("max", "21");
    await event.press("Home");
    await event.press("ArrowRight");
    const reading = trends.locator(".trend-inspector");
    await expect(reading).toContainText("Source row · site-01");
    expect(await page.evaluate(() => window.history.length)).toBe(historyLength);
    await page
      .getByRole("navigation", { name: "Operator workspace" })
      .getByRole("link", { name: "Master data" })
      .press("Enter");
    await expect(page.getByRole("heading", { name: "Master data", exact: true })).toBeVisible();
    await page.goBack();
    await expect(reading).toContainText("Source row · site-01");
    await expect(source).toHaveValue(/target=H1/);
    await page.reload();
    await expect(reading).toContainText("Source row · site-01");
    for (const key of ["evidence_head", "feeder", "input_sha256"]) {
      // A new recording can reuse both the channel and row IDs in the previous capture.
      await source.selectOption({ label: "H1 · Premises · premises-meter" });
      await event.press("Home");
      await page.evaluate((field) => {
        const state = window.history.state;
        window.history.replaceState(
          { ...state, replayTrend: { ...state.replayTrend, [field]: "different" } },
          "",
        );
      }, key);
      await page.reload();
      await expect(source).toHaveValue(/target=T1/);
      await expect(reading).toContainText("Last admitted event");
    }
  } finally {
    proc.kill();
    await stopped;
  }
});

test.describe("recorded time series", () => {
  test.use({
    baseURL: process.env.FMS_EXPORT_URL,
    httpCredentials: { username: "operator", password: "local-browser-test" },
  });
  test("inspect a measured channel from the original bundle and withhold a mismatched series", async ({
    page,
  }) => {
    await page.goto("/");
    await page.getByRole("link", { name: "View active power trend" }).click();
    const trends = page.getByRole("region", { name: "Active power trend" });
    await expect(trends.getByRole("heading")).toBeFocused();
    await expect(trends.locator(".trend-dot")).toHaveCount(1);
    await expect(trends.locator(".trend-gap")).toHaveCount(1);
    await trends.locator("summary").click();
    await expect(trends.getByRole("listitem").first()).toContainText("Rejected");
    await expect(trends.getByRole("listitem").first()).toContainText("t-spike");
    await expect(trends.getByRole("listitem").last()).toContainText("25 kW");
    await page.route("**/api/v1/trends/series?*", async (route) => {
      const response = await route.fetch();
      const body = await response.json();
      await route.fulfill({ json: { ...body, input_sha256: "0".repeat(64) } });
    });
    await trends.getByRole("combobox").selectOption({ label: "H1 · Premises · smgw-H1" });
    await expect(trends.getByRole("alert")).toContainText("different feeder, channel or replay");
    await expect(trends.getByRole("img")).toHaveCount(0);
    await expect(trends.getByRole("listitem")).toHaveCount(0);
  });
});

test("show recorded transformer measurements from the packaged partial-delivery rehearsal", async ({
  page,
}) => {
  await page.goto(process.env.FMS_PARTIAL_URL ?? "");
  const trends = page.getByRole("region", { name: "Active power trend" });
  await expect(trends.getByRole("img")).toBeVisible();
  await trends.locator("summary").click();
  await expect(trends.getByRole("listitem").last()).toContainText("35 kW");
  await expect(trends.getByRole("listitem").first()).toContainText("30.2 kW");
  await page.goto(process.env.FMS_DEMO_URL ?? "");
  await expect(trends).toContainText("This recording has no measurement series");
  await expect(trends.getByRole("img")).toHaveCount(0);
});

test("see that a feeder below the FNN share limits nobody, and why", async ({ browser }) => {
  // The reference day dark-station: the station measures nothing and half the connections are metered.
  const log = join(mkdtempSync(join(tmpdir(), "fms-dark-")), "evidence.jsonl");
  writeFileSync(
    log,
    `${JSON.stringify({
      seq: 1,
      at: "2026-01-14T23:00:00Z",
      prev: "0".repeat(64),
      hash: "f3a993808ec515ca2c2eb72a647454d29cad644e1a874e719563db4640857be1",
      event: { type: "alarm", alarm: "not-determinable", setup: "none", share: 0.5, required: 0.7 },
    })}\n`,
  );
  const proc = spawn(resolve("../../target/release/fmsd"), ["serve", "--log", log, "--port", "0"], {
    env: { ...process.env, FMS_REVIEW_TOKEN: "local-browser-test" },
    stdio: ["ignore", "ignore", "pipe"],
  });
  const stopped = once(proc, "exit");
  try {
    const first = await createInterface({ input: proc.stderr })[Symbol.asyncIterator]().next();
    const base = first.value?.match(/http:\/\/127\.0\.0\.1:\d+/)?.[0];
    if (!base) throw Error("The dark-station replay did not announce its desk");
    const context = await browser.newContext({
      httpCredentials: { username: "operator", password: "local-browser-test" },
    });
    const page = await context.newPage();
    await page.setViewportSize({ width: 320, height: 820 });
    await page.goto(base);
    const state = page.getByRole("region", { name: /Grid state not determinable/ });
    await expect(state).toContainText("50%");
    await expect(state).toContainText("70% required");
    await expect(state.getByRole("meter")).toHaveAttribute("value", "0.5");
    await expect(page.getByRole("region", { name: "Feeder overview" })).toContainText(/Open conditions\s*1/);
    await state.getByRole("link", { name: "evidence #1" }).click();
    await page.getByRole("link", { name: /Grid state not determinable Not determinable/ }).click();
    await expect(page).toHaveURL(/\/incidents\/f3a9/);
    const incident = page.getByRole("article", { name: "Grid state not determinable" });
    await expect(incident).toContainText("Not determinable · 50% of 70% metered");
    const check = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa"]).analyze();
    expect(check.violations.map((v) => v.id)).toEqual([]);
    expect(await page.evaluate(() => document.body.scrollWidth <= innerWidth)).toBe(true);
    await context.close();
  } finally {
    proc.kill();
    await stopped;
  }
});
