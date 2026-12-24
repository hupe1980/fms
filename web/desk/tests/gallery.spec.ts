import { expect, test } from "@playwright/test";
import { audit, reflows } from "./setup";

const gallery = () => `${process.env.FMS_GALLERY_URL}/dev/gallery`;

for (const colorScheme of ["light", "dark"] as const)
  for (const contrast of ["no-preference", "more"] as const)
    test(`every component in ${colorScheme}, contrast ${contrast}`, async ({ page }) => {
      await page.emulateMedia({ colorScheme, contrast });
      const errors: string[] = [];
      page.on("pageerror", (error) => errors.push(error.message));
      for (const lang of ["en", "de"]) {
        await page.goto(`${gallery()}?lang=${lang}`);
        await expect(page.getByRole("region", { name: "Trend", exact: true }).getByRole("img")).toBeVisible();
        await expect(page.locator(".skeleton")).toHaveCSS("opacity", "1");
        await audit(page);
      }
      await page.setViewportSize({ width: 320, height: 820 });
      await reflows(page);
      expect(errors).toEqual([]);
    });

test("a state is a word and an icon beside its tint", async ({ page }) => {
  await page.goto(gallery());
  for (const tone of ["critical", "soon", "done", "info"]) {
    const status = page.locator(`[data-status=${tone}]`).first();
    await expect(status).toHaveText(tone);
    await expect(status.locator("svg")).toBeVisible();
  }
});
