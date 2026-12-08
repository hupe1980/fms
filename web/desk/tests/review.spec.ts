import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";

test.use({ baseURL: process.env.FMS_DEMO_URL });

for (const width of [1280, 320]) {
  test(`investigate, share and return at ${width}px`, async ({ page, baseURL }) => {
    await page.setViewportSize({ width, height: 820 });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    const external: string[] = [];
    page.on("request", (request) => {
      if (new URL(request.url()).origin !== baseURL) external.push(request.url());
    });
    await page.goto("/incidents");
    await expect(page.getByRole("heading", { name: "A & B <Nord>" })).toBeVisible();
    await page.keyboard.press("Tab");
    await expect(page.getByRole("link", { name: "Skip to incidents" })).toBeFocused();
    const search = page.getByLabel("Search incidents");
    await search.fill("H405c");
    await search.press("Enter");
    const row = page.getByRole("link", { name: /Power limit Confirmed H405c/i });
    await row.focus();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("heading", { name: "Power limit", exact: true })).toBeFocused();
    const command = page.getByRole("region", { name: "Command evidence" });
    await expect(command).toContainText("Protected floor");
    await expect(command).toContainText("10.5");
    const why = command.getByText("Why this limit?");
    await why.focus();
    await page.keyboard.press("Enter");
    await expect(
      command.getByRole("listitem").filter({ hasText: /^Limit 10\.5 kW for H405c/ }),
    ).toBeVisible();
    await expect(
      command.getByText(/Estimated loading of T1: .* above the threshold of 360 kW/),
    ).toBeVisible();
    await expect(command.getByText("Read from evidence record #25, not computed.")).toBeVisible();
    await expect(command.getByRole("link", { name: /#80/ })).toHaveAttribute("href", /#record-80$/);
    const record = page.getByRole("link", { name: "Original evidence" }).last();
    await record.focus();
    await page.keyboard.press("Enter");
    await expect(page.locator("pre")).toContainText('"to": "confirmed"');
    await page.reload();
    await expect(page.locator("pre")).toContainText('"seq": 80');
    await page.getByRole("button", { name: "Copy link" }).click();
    const shared = await page.evaluate(() => navigator.clipboard.readText());
    expect(new URL(shared).hash).toBe("#record-80");
    expect([...new URL(shared).searchParams.keys()].sort()).toEqual(["head", "input"]);
    expect(new URL(shared).searchParams.get("input")).toBe("log");
    expect(new URL(shared).searchParams.get("head")).toMatch(/^[0-9a-f]{64}$/);
    expect(await page.evaluate(() => document.body.scrollWidth <= innerWidth)).toBe(true);
    const audit = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa"]).analyze();
    expect(audit.violations.map((x) => x.id)).toEqual([]);
    if (width === 320) {
      await page.getByRole("link", { name: "← Incident register" }).click();
      await expect(row).toBeFocused();
    }
    await page.goto(shared);
    await expect(page.locator("#record-80")).toBeFocused();
    await expect(page.locator("pre")).toContainText('"seq": 80');
    await page.emulateMedia({ media: "print" });
    await expect(page.getByRole("region", { name: "Command evidence" })).toBeVisible();
    await expect(page.locator(".register")).toBeHidden();
    expect(errors).toEqual([]);
    expect(external).toEqual([]);
  });
}
test("a phone opens evidence only after selection and returns to the searched page", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 820 });
  const reads: string[] = [];
  page.on("request", (request) => {
    if (new URL(request.url()).pathname.startsWith("/api/v1/incidents/")) reads.push(request.url());
  });
  await page.goto("/incidents");
  const register = page.getByRole("region", { name: "Incident register" });
  await expect(register.getByRole("status")).toHaveText("Showing 1–25");
  const search = register.getByRole("searchbox");
  await search.fill("H405c");
  await search.press("Enter");
  await expect(register.getByRole("status")).toContainText("matching “H405c”");
  await expect(search).toBeFocused();
  await page.goBack();
  await expect(search).toHaveValue("");
  await page.goForward();
  await expect(search).toHaveValue("H405c");
  await register.getByRole("link", { name: "All", exact: true }).click();
  await register.getByRole("link", { name: "Next" }).click();
  await expect(register.getByRole("status")).toContainText("Showing 26–");
  const row = register.locator(".rows a").first();
  const destination = new URL((await row.getAttribute("href")) ?? "", page.url());
  expect(reads).toHaveLength(0);
  await search.fill("unsubmitted");
  await row.press("Enter");
  await expect(page.locator("#incident-heading")).toBeFocused();
  expect(reads).toHaveLength(1);
  await page.goBack();
  await expect(register.getByRole("status")).toContainText("Showing 26–");
  await expect(search).toHaveValue("");
  await expect(row).toBeFocused();
  await page.goForward();
  const back = page.getByRole("link", { name: "← Incident register" });
  const returnTo = new URL((await back.getAttribute("href")) ?? "", page.url());
  expect(returnTo.searchParams.get("head")).toBe(destination.searchParams.get("head"));
  expect(returnTo.searchParams.get("offset")).toBe("25");
  await back.press("Enter");
  await expect(row).toBeFocused();
  await expect(register.getByRole("status")).toContainText("Showing 26–");
});

test("a phone can recover a shared incident when its register read fails", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 820 });
  await page.goto("/incidents?q=H405c");
  const row = page.getByRole("link", { name: /Power limit Confirmed H405c/i });
  const link = new URL((await row.getAttribute("href")) ?? "", page.url());
  // A correctly encoded existing incident hash must survive both HTML and API routing.
  link.pathname = link.pathname.replace(
    /(incidents\/)(.)/,
    (_, prefix, first: string) => `${prefix}%${first.charCodeAt(0).toString(16)}`,
  );
  await page.route("**/api/v1/incidents?*", (r) => r.fulfill({ status: 503 }), { times: 1 });
  await page.goto(link.href);
  await expect(page.getByRole("alert")).toContainText("503");
  await expect(page.getByRole("region", { name: "Command evidence" })).toHaveCount(0);
  await page.getByRole("button", { name: "Retry" }).press("Enter");
  await expect(page.getByRole("heading", { name: "Power limit", exact: true })).toBeFocused();
  await expect(page.getByRole("region", { name: "Command evidence" })).toBeVisible();
});

test("blocked or incomplete snapshot links offer an explicit keyboard recovery", async ({ page }) => {
  await page.goto("/?q=H405c");
  const row = page.getByRole("link", { name: /Power limit Confirmed H405c/i });
  const selected = new URL((await row.getAttribute("href")) ?? "", page.url());
  for (const variation of ["changed", "missing", "repeated"]) {
    const link = new URL(selected);
    if (variation === "changed") link.searchParams.set("head", "f".repeat(64));
    if (variation === "missing") link.searchParams.delete("input");
    if (variation === "repeated") link.searchParams.append("head", "f".repeat(64));
    await page.goto(link.href);
    await expect(
      page.getByRole("heading", {
        name: variation === "changed" ? "The replay has changed" : "Incomplete snapshot link",
      }),
    ).toBeVisible();
    await expect(page.getByRole("region", { name: "Command evidence" })).toHaveCount(0);
    await expect(page.getByRole("heading", { name: "Incident register" })).toHaveCount(0);
  }
  const recover = page.getByRole("link", { name: "Open current incident register" });
  await recover.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("heading", { name: "Incident register" })).toBeVisible();
});

test("empty search and failed reads recover", async ({ page }) => {
  await page.goto("/?q=AbsentConnection");
  await expect(page.getByText("No incidents match", { exact: false })).toBeVisible();
  await page.route("**/api/v1/incidents?*", (r) => r.fulfill({ status: 503, body: "Unavailable" }), {
    times: 1,
  });
  await page.getByRole("link", { name: "Clear filters" }).click();
  await expect(page.getByRole("alert")).toContainText("503");
  await page.getByRole("button", { name: "Retry" }).click();
  await expect(page.getByRole("heading", { name: "Channel outage" })).toBeVisible();
});

test.describe("offline proposals", () => {
  test.use({
    baseURL: process.env.FMS_EXPORT_URL,
    httpCredentials: { username: "operator", password: "local-browser-test" },
  });
  test("protect a handoff when only the export bytes or one response changes", async ({ page }) => {
    await page.goto("/?q=H1");
    await page
      .getByRole("link", { name: /Power limit.*bay-1/i })
      .first()
      .click();
    await page.getByRole("button", { name: "Copy link" }).click();
    const shared = new URL(await page.evaluate(() => navigator.clipboard.readText()));
    expect(shared.searchParams.get("input")).toMatch(/^[0-9a-f]{64}$/);
    const changed = new URL(shared);
    changed.searchParams.set("input", "f".repeat(64));
    await page.goto(changed.href);
    await expect(page.getByRole("alert")).toContainText("the feeder export differs");
    await expect(page.getByRole("region", { name: "Command evidence" })).toHaveCount(0);

    await page.route("**/api/v1/incidents/*?*", async (route) => {
      const response = await route.fetch();
      const data = await response.json();
      data.source.head = "e".repeat(64);
      await route.fulfill({ response, json: data });
    });
    await page.goto(shared.href);
    await expect(page.getByRole("alert")).toContainText("could not be verified together");
    await expect(page.getByRole("region", { name: "Command evidence" })).toHaveCount(0);
    await page.unroute("**/api/v1/incidents/*?*");
    await page.getByRole("button", { name: "Recheck snapshot" }).click();
    await expect(page.getByRole("region", { name: "Command evidence" })).toBeVisible();
  });
  test("review physical observation coverage with a keyboard on a narrow screen", async ({ page }) => {
    await page.setViewportSize({ width: 320, height: 820 });
    await page.goto("/incidents");
    await expect(page.getByText(/Last decision tick ·/)).toBeVisible();
    const summary = page.locator("summary").filter({ hasText: "Observation coverage" });
    await expect(summary).toContainText("Gaps at 1 of 3 evaluated ticks");
    await summary.focus();
    await page.keyboard.press("Enter");
    const table = page.getByRole("table", { name: "Decision ticks by electrical premises" });
    await expect(table.getByRole("row", { name: /H1/ })).toContainText("#3");
    await expect(table.getByRole("rowheader", { name: "H1" })).toHaveCount(1);
    expect(await page.evaluate(() => document.body.scrollWidth <= innerWidth)).toBe(true);
    const audit = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa"]).analyze();
    expect(audit.violations.map((v) => v.id)).toEqual([]);
  });
  for (const field of ["input_sha256", "evidence_head"])
    test(`withhold coverage with a different ${field}`, async ({ page }) => {
      await page.route("**/api/v1/replay/coverage", async (route) => {
        const response = await route.fetch();
        await route.fulfill({ response, json: { ...(await response.json()), [field]: "a".repeat(64) } });
      });
      await page.goto("/incidents");
      await page.locator("summary").filter({ hasText: "Observation coverage" }).click();
      await expect(page.getByRole("alert")).toContainText(
        "Observation coverage belongs to a different replay",
      );
      await expect(page.getByRole("table")).toHaveCount(0);
    });
  test("trace a rejected transformer sample on a narrow screen", async ({ page }) => {
    await page.setViewportSize({ width: 320, height: 820 });
    await page.goto("/incidents");
    await page.getByRole("link", { name: /Rejected observation.*smgw-H1/i }).click();
    const rejection = page.getByRole("region", { name: "Rejected reading" });
    await expect(rejection.getByText(/standard deviations/)).toBeVisible();
    await expect(rejection.getByText("Grid asset T1 · 100000 kW")).toBeVisible();
    await expect(rejection.getByText(/Row t-spike · smgw-H1/)).toBeVisible();
    expect(await page.evaluate(() => document.body.scrollWidth <= innerWidth)).toBe(true);
  });
  test("trace a proposed limit to its original measurement", async ({ page }) => {
    await page.goto("/incidents");
    const search = page.getByLabel("Search incidents");
    await search.fill("H1");
    await search.press("Enter");
    await expect(page.getByRole("link", { name: /Power limit.*bay-1/i })).toBeVisible();
    await page.getByRole("link", { name: /Power limit.*ems-1/i }).click();
    await expect(page.getByText("Proposed limit", { exact: false }).first()).toBeVisible();
    await expect(page.getByText("Electrical connection", { exact: true })).toBeVisible();
    await expect(page.getByText("C1137355923", { exact: true })).toBeVisible();
    await expect(page.getByText("WB-a, WB-b", { exact: true })).toBeVisible();
    await expect(page.getByText(/7.56 kW.*4.5.2/)).toBeVisible();
    const readings = page.getByText("Source readings (2)");
    await readings.focus();
    await page.keyboard.press("Enter");
    await expect(page.getByText(/Row m-001/)).toBeVisible();
    await expect(page.getByText("Premises H1 · 25 kW")).toBeVisible();
    await expect(page.getByText("Grid asset T1 · 25 kW")).toBeVisible();
    await expect(page.getByText(/Row t-001 · smgw-H1/)).toBeVisible();
    await expect(page.getByText("Offline proposal · no field response")).toBeVisible();
    await page.getByText("Why this limit?").click();
    await expect(
      page
        .getByRole("listitem")
        .filter({ hasText: /^Protected floor 7\.56 kW: EMS: .*\[Ziff\. 4\.5\.2\]\.$/ }),
    ).toBeVisible();
  });
});
