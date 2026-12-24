import { expect, test } from "@playwright/test";
import { audit, reflows } from "./setup";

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
    const figure = page.locator(".feeder-map");
    const map = figure.getByRole("img", { name: /Map of the whole feeder, north up/ });
    await expect(map).toBeVisible();
    await expect(figure.getByRole("button", { name: "Map" })).toHaveAttribute("aria-pressed", "true");
    await expect(figure.locator(".map-scale span").last()).toHaveText(/^\d+\s(m|km)$/);

    // The supply path follows the selected node on the map.
    const branch = page.getByRole("link", { name: /L1-01.*B1N01/ });
    await branch.click();
    await expect(panel).toContainText("B1N01");
    await expect(map.locator(".map-route")).toHaveAttribute("d", /^M[\d.]+ [\d.]+L/);

    await figure.getByRole("button", { name: "Schematic" }).click();
    await expect(figure.getByRole("img", { name: /^Whole feeder\./ })).toBeVisible();
    await expect(figure.getByRole("button", { name: "Schematic" })).toHaveAttribute("aria-pressed", "true");
    await figure.getByRole("button", { name: "Map" }).click();

    await audit(page, ".feeder-map");
    await audit(page, ".node-panel");
    await reflows(page);
    expect(foreign).toEqual([]);
  });
}
