// What the hands do must not be undone by what the screen loads: the focus stays, the time runs
// on, the frame offers only what is served, and nothing is squeezed out of reading.
import { expect, test } from "@playwright/test";
import { areas, demo } from "./setup";

test("closing a record leaves the focus on its link", async ({ page }) => {
  await page.goto(`${demo()}/incidents`);
  await page.locator(".register li a").first().press("Enter");
  await expect(page.locator("#incident-heading")).toBeFocused();
  const record = page.getByRole("link", { name: "Original evidence" }).first();
  await record.press("Enter");
  await expect(record).toHaveAttribute("aria-expanded", "true");
  await record.press("Enter");
  await expect(record).toHaveAttribute("aria-expanded", "false");
  await expect(record).toBeFocused();
});

test("moving through an assigned feeder keeps one frame and a place for the focus", async ({ page }) => {
  const { source } = await (await page.request.get(`${demo()}/api/v1/feeder`)).json();
  const scope = new URLSearchParams({ feeder: source.feeder });
  await page.goto(`${demo()}/?${scope}`);
  const nav = await areas(page);
  const all = await nav.getByRole("link").count();
  expect(all).toBeGreaterThan(2);
  await page.evaluate(() => {
    Object.assign(window, { frame: document.getElementById("workspace") });
  });
  // The register reads its own source, so the assignment is checked again.
  await page.route("**/api/v1/incidents?*", async (route) => {
    await new Promise((resolve) => setTimeout(resolve, 400));
    await route.continue();
  });
  await nav.getByRole("link", { name: "Incidents" }).press("Enter");
  await expect(nav.getByRole("link", { name: "Incidents" })).toBeFocused();
  await expect(nav.getByRole("link")).toHaveCount(all);
  await expect(page.getByRole("heading", { name: "Incident register" })).toBeVisible();
  await expect(nav.getByRole("link", { name: "Incidents" })).toBeFocused();
  expect(
    await page.evaluate(
      () => (window as unknown as { frame: Element }).frame === document.getElementById("workspace"),
    ),
  ).toBe(true);
});

test("a master-data search keeps the field, and German kinds find their devices", async ({ page }) => {
  await page.goto(`${demo()}/master-data?lang=de`);
  const field = page.locator("#inventory-query");
  await field.fill("Wärmepumpe");
  await field.press("Enter");
  await expect(page).toHaveURL(/q=W%C3%A4rmepumpe/);
  await expect(field).toBeFocused();
  await expect(field).toHaveValue("Wärmepumpe");
  await expect(page.locator(".site-card").first()).toBeVisible();
  await page.goBack();
  await expect(field).toHaveValue("");
});

test("the frame offers no area before the service has named what it serves", async ({ page }) => {
  await page.route("**/api/v1/feeder", (route) => route.fulfill({ status: 503 }));
  await page.goto(`${demo()}/`);
  await expect(page.getByRole("alert")).toBeVisible();
  const nav = await areas(page);
  await expect(nav.getByRole("link")).toHaveCount(1);
});

test("how long ago keeps counting while the page stays open", async ({ page }) => {
  await page.clock.install();
  await page.route("**/api/v1/feeder", async (route) => {
    const response = await route.fetch();
    const view = await response.json();
    const now = await page.evaluate(() => new Date().toISOString());
    view.source.last_tick_at = now;
    await route.fulfill({ json: view });
  });
  await page.goto(`${demo()}/`);
  const band = page.getByRole("group", { name: "Where the data comes from" });
  await expect(band).toContainText("Last decision tick");
  await page.clock.fastForward(5 * 60_000);
  await expect(band).toContainText(/[45] min/);
});

test("the selected record of a plant check has room at every width", async ({ page }) => {
  for (const width of [360, 768, 1024, 1280, 1600]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto(`${demo()}/plant-check?plant=PV-17`);
    const detail = page.locator("[aria-live=polite]").filter({ has: page.locator("strong") });
    await expect(detail.first()).toBeVisible();
    const box = await detail.first().boundingBox();
    expect(box?.width, `at ${width} px`).toBeGreaterThan(200);
  }
});

test("a focus is seen at three to one on its background", async ({ page }) => {
  for (const scheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    await page.goto(`${demo()}/configuration`);
    await page.keyboard.press("Tab");
    await page.keyboard.press("Tab");
    const ratio = await page.evaluate(() => {
      const canvas = new OffscreenCanvas(1, 1).getContext("2d", { willReadFrequently: true });
      if (!canvas) throw Error("no canvas");
      const luminance = (colour: string) => {
        canvas.clearRect(0, 0, 1, 1);
        canvas.fillStyle = getComputedStyle(document.documentElement).backgroundColor;
        canvas.fillRect(0, 0, 1, 1);
        canvas.fillStyle = colour;
        canvas.fillRect(0, 0, 1, 1);
        const [r, g, b] = [...canvas.getImageData(0, 0, 1, 1).data]
          .slice(0, 3)
          .map((c) => c / 255)
          .map((c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
        return 0.2126 * r + 0.7152 * g + 0.0722 * b;
      };
      const focused = document.activeElement as Element;
      const [a, b] = [
        luminance(getComputedStyle(focused).outlineColor),
        luminance(getComputedStyle(document.body).backgroundColor),
      ].sort((x, y) => y - x);
      return (a + 0.05) / (b + 0.05);
    });
    expect(ratio, scheme).toBeGreaterThanOrEqual(3);
  }
});
