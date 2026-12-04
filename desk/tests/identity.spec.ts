import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";

// Behind the operator's authenticating proxy, which names the person in X-Forwarded-User.
test.use({
  baseURL: process.env.FMS_NAMED_URL,
  httpCredentials: { username: "operator", password: "named-browser-test" },
  extraHTTPHeaders: { "X-Forwarded-User": "Jana Schulz" },
});

for (const width of [1280, 320]) {
  test(`the desk names the signed-in operator at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 820 });
    await page.goto("/incidents");
    const banner = page.getByRole("banner");
    await expect(banner).toContainText("Signed in as Jana Schulz");
    await expect(banner.getByTitle("Signed in as Jana Schulz")).toBeVisible();
    const scan = await new AxeBuilder({ page }).include("header").analyze();
    expect(scan.violations).toEqual([]);
  });
}

test.describe("without the proxy's header", () => {
  test.use({ extraHTTPHeaders: {} });
  test("the desk opens nothing", async ({ request }) => {
    expect((await request.get("/api/v1/incidents")).status()).toBe(401);
    expect((await request.get("/api/v1/session")).status()).toBe(401);
  });
});
