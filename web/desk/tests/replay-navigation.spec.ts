import { expect, test } from "@playwright/test";
import { areas } from "./setup";

test("open the incident's exact commissioned premises and hand off the assigned feeder", async ({ page }) => {
  const base = process.env.FMS_PARTIAL_URL ?? "";
  const source = (await (await page.request.get(`${base}/api/v1/feeder`)).json()).source;
  await page.setViewportSize({ width: 320, height: 820 });
  await page.goto(`${base}/?${new URLSearchParams({ feeder: source.feeder })}`);
  await page.getByRole("link", { name: "Investigate partial delivery" }).press("Enter");
  await expect(page).toHaveURL(/\/incidents\//);
  const incidentUrl = page.url();
  const inspect = page.getByRole("link", { name: /^Inspect premises H[12]$/ });
  const premises = (await inspect.textContent())?.trim().split(" ").at(-1) ?? "";
  const link = new URL((await inspect.getAttribute("href")) ?? "", base);
  expect(link.searchParams.get("premises")).toBe(premises);
  expect(link.searchParams.get("feeder")).toBe(source.feeder);
  expect(link.searchParams.get("head")).toBe(source.head);
  expect(link.searchParams.get("input")).toBe("log");
  await inspect.press("Enter");
  await expect(page.locator(".site-card")).toHaveCount(1);
  await expect(page.locator(".site-card[open] summary")).toBeFocused();
  await expect(page.locator(".site-inside")).toContainText(premises === "H1" ? "ems-1" : "ems-2");
  await page.getByRole("link", { name: /Locate .* on the feeder/ }).press("Enter");
  await expect(page.getByRole("heading", { name: "Feeder topology" })).toBeVisible();
  await page.goBack();
  await expect(page.locator(".site-card[open]")).toBeVisible();
  await page.goBack();
  await expect(page).toHaveURL(incidentUrl);
  await page.getByRole("button", { name: "Copy link" }).click();
  await expect(page.getByText("Link copied")).toBeVisible();
  const copy = new URL(await page.evaluate(() => navigator.clipboard.readText()));
  expect(copy.searchParams.get("feeder")).toBe(source.feeder);
  expect(copy.searchParams.get("head")).toBe(source.head);
  link.searchParams.set("premises", "H");
  await page.goto(link.href);
  await expect(page.getByText("No premises match this view.")).toBeVisible();
  await expect(page.locator(".site-card")).toHaveCount(0);
  await page.getByRole("link", { name: "Show all premises" }).press("Enter");
  await expect(page.locator(".site-card")).toHaveCount(2);
  await page.route("**/api/v1/premises?*", async (route) => {
    const response = await route.fetch();
    const catalog = await response.json();
    catalog.source.feeder = "Another feeder with the same recording";
    await route.fulfill({ json: catalog });
  });
  await page.reload();
  await expect(page.getByRole("alert")).toContainText("different feeder or replay");
  await expect(page.locator(".site-card")).toHaveCount(0);
});

test("follow an assigned and pinned feeder to topology, premises, configuration and incidents", async ({
  page,
}) => {
  const base = process.env.FMS_DEMO_URL ?? "";
  const feeder = (await (await page.request.get(`${base}/api/v1/feeder`)).json()).source;
  const scope = { feeder: feeder.feeder, head: feeder.head, input: feeder.input_sha256 ?? "log" };
  await page.goto(`${base}/?${new URLSearchParams(scope)}`);
  const nav = await areas(page);
  const branch = page.getByRole("link", { name: /L1-01.*B1N01/ });
  function assertScope(href: string) {
    const actual = new URL(href, base).searchParams;
    for (const [key, value] of Object.entries(scope)) expect(actual.getAll(key)).toEqual([value]);
  }
  await expect(page).toHaveTitle(`Network overview · ${scope.feeder} · FMS`);
  await nav.getByRole("link", { name: "OpenADR rehearsal" }).press("Enter");
  assertScope(page.url());
  await expect(page.getByRole("heading", { name: "OpenADR rehearsal" })).toBeVisible();
  await nav.getByRole("link", { name: "Network overview" }).press("Enter");
  assertScope(page.url());
  assertScope((await branch.getAttribute("href")) ?? "");
  await branch.press("Enter");
  await page.getByRole("link", { name: /View premises at this node/ }).press("Enter");
  await expect(page).toHaveTitle(`Master data · ${scope.feeder} · FMS`);
  await page.getByLabel("Search master data").fill("H101a");
  await page.getByLabel("Search master data").press("Enter");
  await expect(page.locator(".site-card").first()).toContainText("H101a");
  assertScope(page.url());
  await nav.getByRole("link", { name: "Configuration" }).click();
  await expect(page).toHaveTitle(`Configuration · ${scope.feeder} · FMS`);
  assertScope(page.url());
  await nav.getByRole("link", { name: "Incidents" }).click();
  await expect(page).toHaveTitle(`Incidents · ${scope.feeder} · FMS`);
  assertScope(page.url());
  await page.goBack();
  await page.route("**/api/v1/feeder", async (route) => {
    const response = await route.fetch();
    const view = await response.json();
    view.source.head = "0".repeat(64);
    await route.fulfill({ json: view });
  });
  await page.reload();
  await expect(page.getByRole("heading", { name: "The replay has changed" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Configuration" })).toHaveCount(0);
  await expect(page).toHaveTitle("The replay has changed · FMS");
});
