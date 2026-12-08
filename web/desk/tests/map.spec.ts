import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";

for (const width of [1280, 320]) {
  test(`draw the demo feeder where it lies at ${width} px, without leaving the desk`, async ({ page }) => {
    const base = process.env.FMS_DEMO_URL ?? "";
    const foreign: string[] = [];
    page.on("request", (r) => {
      if (new URL(r.url()).origin !== new URL(base).origin) foreign.push(r.url());
    });
    await page.setViewportSize({ width, height: 900 });
    await page.goto(base);
    const panel = page.getByRole("complementary", { name: "Selected node" });
    const map = panel.getByRole("img", { name: /Map of the whole feeder, north up/ });
    await expect(map).toBeVisible();
    await expect(panel.getByRole("button", { name: "Map" })).toHaveAttribute("aria-pressed", "true");
    await expect(map.locator(".map-scale text").first()).toHaveText(/^\d+ (m|km)$/);

    // The supply path follows the selected node on the map.
    const branch = page.getByRole("link", { name: /L1-01.*B1N01/ });
    await branch.click();
    await expect(panel).toContainText("B1N01");
    await expect(map.locator(".map-route")).toHaveAttribute("d", /^M[\d.]+ [\d.]+L/);

    await panel.getByRole("button", { name: "Schematic" }).click();
    await expect(panel.getByRole("img", { name: /^Whole feeder\./ })).toBeVisible();
    await expect(panel.getByRole("button", { name: "Schematic" })).toHaveAttribute("aria-pressed", "true");
    await panel.getByRole("button", { name: "Map" }).click();

    const check = await new AxeBuilder({ page })
      .include(".node-panel")
      .withTags(["wcag2a", "wcag2aa", "wcag21aa"])
      .analyze();
    expect(check.violations.map((v) => v.id)).toEqual([]);
    expect(await page.evaluate(() => document.body.scrollWidth <= innerWidth)).toBe(true);
    expect(foreign).toEqual([]);
  });
}
