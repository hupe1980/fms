import { expect, test } from "@playwright/test";
import type { components } from "../src/schema";
import { audit, demo, reflows, telemetryPage } from "./setup";
import { at, initial, next, point, proposal } from "./station";

test.beforeEach(async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 840 });
  await telemetryPage(page);
});

test("pause, resume and inspect a stale point after the station disconnects", async ({ page }) => {
  await page.clock.install();
  let current = initial;
  let reads = 0;
  let status = 200;
  await page.route("**/api/v1/telemetry", async (route) => {
    reads += 1;
    await route.fulfill({ status, json: current });
  });
  await page.goto(new URL("/telemetry", demo()).href);
  await expect(page.getByRole("heading", { name: "North" })).toBeVisible();
  await expect(page.locator(".telemetry-state[role=status]")).toContainText("Station connected");
  await expect(page.getByText("IEC 62351-3 · TLSv1_3", { exact: false })).toBeVisible();
  const reading = page.getByRole("article", { name: "Grid asset T1" });
  await expect(reading).toContainText("25 kW");
  await expect(reading.getByText("2 s", { exact: true })).toBeVisible();
  await expect(reading.getByText("Fresh", { exact: true })).toBeVisible();
  await expect(reading.locator("time").first()).toHaveAttribute("datetime", point.measured_at ?? "");
  await expect(reading.locator("time").last()).toHaveAttribute("datetime", at);
  await expect(page.getByRole("region", { name: "Proposed limits" })).toContainText("ems-1 · 7.56 kW");
  await expect(page.getByText("Constraint on T1")).toBeVisible();
  await page.getByRole("button", { name: "Pause updates" }).focus();
  await page.keyboard.press("Enter");
  const whilePaused = reads;
  current = {
    ...initial,
    connection: "disconnected",
    updated_at: next,
    last_tick_at: next,
    points: [{ ...point, freshness: "stale" }],
  };
  await page.clock.fastForward(12_000);
  expect(reads).toBe(whilePaused);
  await expect(page.locator(".telemetry-state[role=status]")).toContainText("Display paused");
  // Paused, nothing on screen claims to be true now.
  await expect(page.locator(".telemetry-state[role=status]")).toContainText("When paused: Station connected");
  await expect(reading.getByText("When paused: Fresh", { exact: true })).toBeVisible();
  await expect(page.locator('[data-status="done"]')).toHaveCount(0);
  await page.getByRole("button", { name: "Resume updates" }).click();
  await expect(page.locator(".telemetry-state[role=status]")).toContainText("Station disconnected");
  await expect(reading.getByText("Stale", { exact: true })).toBeVisible();
  await expect(reading.getByText("5 min 3 s", { exact: true })).toBeVisible();
  await reflows(page);
  await audit(page);

  status = 503;
  await page.clock.fastForward(3_000);
  await expect(page.getByRole("alert")).toContainText("Desk feed unavailable");
  // The value is withdrawn; the page around it stays, with whatever was opened on it.
  await expect(reading).toContainText("Not known");
  await expect(reading).not.toContainText("25 kW");
  await expect(page.locator(".telemetry-state[role=status]")).not.toContainText("Station");
  await expect(page.getByRole("definition").filter({ hasText: "Not known" })).toBeVisible();
  await audit(page);
  status = 200;
  current = {
    ...current,
    capture: "complete",
    ignored: 1,
    points: [{ ...point, value: null, quality: "invalid", freshness: "rejected" }],
  };
  await page.clock.fastForward(3_000);
  await expect(reading.getByText("Rejected", { exact: true })).toBeVisible();
  await expect(reading.getByText("invalid", { exact: true })).toBeVisible();
  await expect(page.locator(".telemetry-state[role=status]")).toContainText("Capture complete");
  const completeCount = reads;
  await page.clock.fastForward(12_000);
  expect(reads).toBe(completeCount);
});

test("review the original proposal as current readings change", async ({ page }) => {
  await page.clock.install();
  let current = initial;
  await page.route("**/api/v1/telemetry", (route) => route.fulfill({ json: current }));
  await page.goto(new URL("/telemetry", demo()).href);
  const list = page.getByRole("region", { name: "Proposed limits" });
  const summary = list.locator("summary").filter({ hasText: "ems-1" });
  await summary.focus();
  await page.keyboard.press("Enter");
  const detail = list.locator("details[open]").filter({ hasText: "ems-1" });
  await expect(detail.getByRole("heading", { name: "Relieve congestion" })).toBeVisible();
  for (const text of [
    "25.2 kW",
    "22 kW",
    "Reconciled",
    "4.2 kW",
    "25 kW",
    "Grid asset · station-rtu · CA 1 / IOA 100",
    "Replay evidence record #7",
  ]) {
    await expect(detail.getByText(text, { exact: true })).toBeVisible();
  }
  await expect(detail.locator(`time[datetime="${proposal.valid_until}"]`)).toBeVisible();
  await expect(detail.locator(`time[datetime="${point.measured_at}"]`)).toBeVisible();
  current = {
    ...initial,
    points: [{ ...point, value: 10, measured_at: next, arrived_at: next }],
    updated_at: next,
    proposals: [proposal, { ...proposal, evidence_seq: 9, at: next, target: "other" }],
    proposal_count: 2,
  };
  await page.clock.fastForward(3000);
  await expect(page.getByRole("article", { name: "Grid asset T1" })).toContainText("10 kW");
  await expect(detail.getByText("25 kW", { exact: true })).toBeVisible();
  await expect(summary).toBeFocused();
  await reflows(page);
  await audit(page);
  await page.keyboard.press("Space");
  await expect(list.locator("details[open]")).toHaveCount(0);
  await page.getByText("Evidence head", { exact: true }).click();
  const copy = page.getByRole("button", { name: "Copy evidence head" });
  await copy.click();
  await expect(page.getByText("Evidence head copied.")).toBeVisible();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(initial.head);
  await page.evaluate(() => {
    Object.defineProperty(navigator.clipboard, "writeText", {
      value: async () => {
        throw new Error("denied");
      },
    });
  });
  await copy.click();
  await expect(page.getByText("Select and copy the evidence head shown above.")).toBeVisible();
  await expect(page.locator(".telemetry-head p")).toHaveText(initial.head);
});

test("identify the selected voltage node separately from its power inputs", async ({ page }) => {
  const inputs = Array.from({ length: 12 }, (_, i) => ({
    ...proposal.inputs[0],
    kind: "connection" as const,
    target: `H${i}`,
    value: null,
    arrived_at: null,
    ca: null,
    ioa: null,
  }));
  await page.route("**/api/v1/telemetry", (route) =>
    route.fulfill({
      json: {
        ...initial,
        capture: "complete",
        proposals: [
          {
            ...proposal,
            asset: "voltage",
            cause: "restore",
            constraint: {
              kind: "voltage",
              voltage_node: "far-bus",
              estimate: 0.91,
              threshold: 0.92,
              unit: "p.u.",
              quality: "measured",
            },
            input_count: 13,
            inputs,
          },
        ],
      },
    }),
  );
  await page.goto(new URL("/telemetry", demo()).href);
  const list = page.getByRole("region", { name: "Proposed limits" });
  await list.locator("summary").click();
  await expect(list.getByText("Voltage at node far-bus")).toBeVisible();
  await expect(list.getByText("0.91 p.u.")).toBeVisible();
  await expect(list.getByText("0.92 p.u.")).toBeVisible();
  await expect(list.getByText("All contributing inputs measured")).toBeVisible();
  await expect(list.getByText("Restore capacity")).toBeVisible();
  await expect(list.getByText("Value unavailable", { exact: true })).toHaveCount(12);
  await expect(list.getByText(/Showing 12 of 13 inputs.*Replay evidence record #7/)).toBeVisible();
});

test("find commissioned points in a full-size mapping on a narrow screen", async ({ page }) => {
  const points = Array.from({ length: 512 }, (_, i) => ({
    ...point,
    target: `Meter-${i + 1}`,
    ioa: i + 1,
    freshness: i === 420 ? "stale" : "fresh",
  }));
  const identity = { feeder: initial.feeder, input_sha256: null, evidence_head: initial.head };
  const channels = points.map(({ kind, target }) => ({ source: initial.source, kind, target }));
  await page.route("**/api/v1/trends", (route) => route.fulfill({ json: { ...identity, channels } }));
  await page.route("**/api/v1/trends/series?*", (route) => {
    const channel = Object.fromEntries(new URL(route.request().url()).searchParams);
    return route.fulfill({
      json: { ...identity, channel, unit: "kW", total: 0, max_age_seconds: 300, samples: [] },
    });
  });
  await page.route("**/api/v1/telemetry", (route) =>
    route.fulfill({ json: { ...initial, capture: "complete", points } }),
  );
  await page.goto(new URL("/telemetry", demo()).href);
  const pages = page.getByRole("group", { name: "Measurement point pages" });
  await expect(page.getByRole("article")).toHaveCount(24);
  await expect(pages).toContainText("1–24 of 512");
  await pages.getByRole("button", { name: "Next" }).click();
  await expect(pages).toContainText("25–48 of 512");
  const search = page.getByRole("searchbox", { name: "Find a point" });
  await search.fill("stale");
  await expect(page.getByRole("article")).toHaveCount(1);
  await expect(page.getByRole("article", { name: "Grid asset Meter-421" })).toBeVisible();
  await page
    .getByRole("article", { name: "Grid asset Meter-421" })
    .getByRole("button", { name: /^View trend/ })
    .focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("heading", { name: "Measured trend" })).toBeFocused();
  await expect(page.getByRole("combobox", { name: "Measurement channel" })).toHaveValue(
    new URLSearchParams({ source: initial.source, kind: "asset", target: "Meter-421" }).toString(),
  );
  await search.fill("ioa 512");
  await expect(page.getByRole("article", { name: "Grid asset Meter-512" })).toBeVisible();
  await search.fill("Missing");
  await expect(page.getByText("No measurement points match your search.")).toBeVisible();
  await search.fill("");
  await expect(pages).toContainText("1–24 of 512");
  await page.getByRole("link", { name: "Jump to proposed limits" }).click();
  await expect(page.getByRole("heading", { name: "Proposed limits" })).toBeFocused();
});

test("inspect actual signed readings, outage gaps and new checkpoints without mixing live channels", async ({
  page,
}) => {
  await page.clock.install();
  let snapshot = initial;
  const primary = { source: "west&meter", kind: "asset" as const, target: "same/id" };
  const other = { ...primary, kind: "connection" as const };
  const identity = { feeder: initial.feeder, input_sha256: null, evidence_head: initial.head };
  const data: components["schemas"]["TrendSample"][] = [
    {
      row_id: "one",
      status: "observed",
      at: "2026-11-24T17:30:00Z",
      arrived_at: "2026-11-24T17:30:01Z",
      value: -3.5,
    },
    {
      row_id: "two",
      status: "withdrawn",
      at: "2026-11-24T17:31:00Z",
      arrived_at: "2026-11-24T17:31:00Z",
      value: null,
    },
    { row_id: "three", status: "observed", at: "2026-11-24T18:02:03Z", arrived_at: at, value: 25 },
  ];
  let reads = 0;
  let catalogReads = 0;
  await page.route("**/api/v1/telemetry", (route) => route.fulfill({ json: snapshot }));
  await page.route("**/api/v1/trends", (route) => {
    catalogReads++;
    return route.fulfill({ json: { ...identity, channels: [primary, other] } });
  });
  await page.route("**/api/v1/trends/series?*", (route) => {
    reads++;
    const params = new URL(route.request().url()).searchParams;
    expect(params.get("source")).toBe(primary.source);
    expect(params.get("target")).toBe(primary.target);
    const asset = params.get("kind") === "asset";
    return route.fulfill({
      json: {
        ...identity,
        channel: asset ? primary : other,
        unit: "kW",
        max_age_seconds: 300,
        total: asset ? 123 : 0,
        samples: asset ? data : [],
      },
    });
  });
  await page.goto(new URL("/telemetry", demo()).href);
  const trends = page.getByRole("region", { name: "Measured trend" });
  await expect(trends.locator(".trend-dot")).toHaveCount(2);
  await expect(trends.locator(".trend-gap")).toHaveCount(1);
  await expect(trends.getByText("No events for over 5 min")).toBeVisible();
  const slider = trends.getByRole("slider", { name: "Inspect event" });
  await slider.focus();
  await page.keyboard.press("Home");
  await expect(slider).toHaveAttribute("aria-valuetext", /−3.5\s*kW/);
  await page.keyboard.press("ArrowRight");
  await expect(trends.locator(".trend-value")).toHaveText("Withdrawn");
  await trends.locator("summary").click();
  await expect(trends.getByRole("listitem").last().locator("time").last()).toHaveAttribute(
    "datetime",
    "2026-11-24T17:30:01Z",
  );
  await expect(trends).toContainText("Latest 3 of 123");
  await page.getByRole("button", { name: "Pause updates" }).click();
  const frozen = reads;
  const received = "2026-11-24T18:03:03Z";
  data.push(
    { row_id: "four", status: "observed", at: received, arrived_at: received, value: 4.2 },
    { row_id: "delay", status: "observed", at: at, arrived_at: received, value: 5 },
    { row_id: "repeat", status: "observed", at: received, arrived_at: received, value: 4.2 },
  );
  const offline = "2026-11-24T18:12:00Z";
  snapshot = { ...initial, connection: "disconnected", updated_at: offline };
  await page.clock.fastForward(6_000);
  expect(reads).toBe(frozen);
  await page.getByRole("button", { name: "Resume updates" }).click();
  await expect(trends.locator(".trend-dot")).toHaveCount(5);
  await expect(trends.locator(".trend-guide")).toHaveCount(1);
  await expect(trends.locator(".trend-silence")).toHaveCount(2);
  await expect(trends.locator(".trend-time-axis time").last()).toHaveAttribute(
    "datetime",
    new Date(offline).toISOString(),
  );
  await expect(trends.locator(".trend-value")).toHaveText("Withdrawn");
  expect(catalogReads).toBe(1);
  await audit(page, ".trends");
  await reflows(page);
  await trends.getByRole("combobox").selectOption({ label: "same/id · Premises · west&meter" });
  await expect(trends.getByText("No observations recorded for this channel yet.")).toBeVisible();
  await expect(trends.getByRole("img")).toHaveCount(0);
});

test("read a busbar voltage against its band beside the alarm it raised", async ({ page }) => {
  const busbar = { source: initial.source, kind: "busbar" as const, target: "L2" };
  const identity = { feeder: initial.feeder, input_sha256: null, evidence_head: initial.head };
  const samples = [229.4, 206.2, 204.8].map((value, i) => ({
    row_id: `v${i}`,
    status: "observed" as const,
    at: `2026-11-24T18:0${i}:00Z`,
    arrived_at: `2026-11-24T18:0${i}:01Z`,
    value,
  }));
  await page.route("**/api/v1/telemetry", (route) =>
    route.fulfill({
      json: {
        ...initial,
        capture: "complete",
        points: [{ ...point, ...busbar, ioa: 110, value: 204.8, unit: "V" }],
        proposal_count: 0,
        proposals: [],
        alarms: [
          {
            title: "Voltage below the band",
            subject: "N7 · L2",
            outcome: "Out of band",
            since: "2026-11-24T18:01:00Z",
            evidence_seq: 4,
          },
        ],
      } satisfies typeof initial,
    }),
  );
  await page.route("**/api/v1/trends", (route) =>
    route.fulfill({ json: { ...identity, channels: [busbar] } }),
  );
  await page.route("**/api/v1/trends/series?*", (route) =>
    route.fulfill({
      json: { ...identity, channel: busbar, unit: "V", total: 3, max_age_seconds: 300, samples },
    }),
  );
  await page.goto(new URL("/telemetry", demo()).href);
  await expect(page.getByRole("article", { name: "Busbar L2" })).toContainText("204.8 V");
  const alarms = page.getByRole("region", { name: "Open alarms" });
  await expect(alarms.getByRole("listitem")).toContainText("Voltage below the band");
  await expect(alarms.getByRole("listitem")).toContainText("Out of band");
  const trend = page.getByRole("region", { name: "Measured trend" });
  await expect(trend.getByRole("img")).toHaveAccessibleName(/^Voltage over time: 3 measured values/);
  await expect(trend.locator(".trend-band")).toHaveCount(2);
  await expect(trend.locator(".trend-value")).toHaveText(/204.8\s*V/);
  await reflows(page);
  await audit(page);
  await page.goto(new URL("/telemetry?lang=de", demo()).href);
  await expect(page.getByRole("region", { name: "Offene Meldungen" })).toContainText(
    "Spannung unter dem Band",
  );
});

test("a group says which node leads and how many more may fail", async ({ page }) => {
  await page.clock.install();
  let current = {
    ...initial,
    cluster: { node: 1, members: 3, leader: 1 as number | null, spare: 1 as number | null },
  };
  await page.route("**/api/v1/telemetry", (route) => route.fulfill({ json: current }));
  await page.goto(new URL("/telemetry", demo()).href);
  const group = page.getByRole("definition").filter({ hasText: "Node 1 of 3" });
  await expect(group).toHaveText("Node 1 of 3 · leading · one node may fail");
  current = { ...current, cluster: { ...current.cluster, spare: 0 } };
  await page.clock.fastForward(3_000);
  await expect(group).toContainText("No further node may fail");
  current = { ...current, connection: "standby", cluster: { ...current.cluster, leader: 2, spare: null } };
  await page.clock.fastForward(3_000);
  await expect(group).toHaveText("Node 1 of 3 · node 2 is leading");
  await expect(page.locator(".telemetry-state[role=status]")).toContainText("Standby");
  current = { ...current, cluster: { ...current.cluster, leader: null } };
  await page.clock.fastForward(3_000);
  await expect(group).toContainText("Nothing is decided and nothing is sent.");
  await reflows(page);
  await audit(page);
});
