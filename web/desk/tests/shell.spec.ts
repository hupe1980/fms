import { writeFileSync } from "node:fs";
import { expect, type Page, test } from "@playwright/test";
import { areas, audit, demo, reflows, serve, telemetryPage } from "./setup";
import { initial } from "./station";

const english = {
  nav: "Operator workspace",
  areas: [
    "Network overview",
    "Incidents",
    "Master data",
    "Configuration",
    "Plant reviews",
    "OpenADR rehearsal",
  ],
  search: "Search or run a command",
  topology: "Feeder topology",
  rating: "400 kW rating · Bus ONS",
};
const german = {
  nav: "Arbeitsbereiche",
  areas: ["Netzübersicht", "Vorfälle", "Stammdaten", "Konfiguration", "Anlagenprüfungen", "OpenADR-Probe"],
  search: "Suchen oder Befehl",
  topology: "Strangtopologie",
  rating: "400 kW",
};

for (const [locale, words, code] of [
  ["en-US", english, "en"],
  ["de-DE", german, "de"],
  ["fr-FR", german, "de"],
] as const)
  test.describe(`a browser that prefers ${locale}`, () => {
    test.use({ locale });
    test(`reads the desk in ${code}`, async ({ page }) => {
      await page.goto(demo());
      await expect(page.locator("html")).toHaveAttribute("lang", code);
      await expect(page.getByRole("navigation", { name: words.nav }).getByRole("link")).toHaveText([
        ...words.areas,
      ]);
      await expect(page.getByRole("button", { name: words.search })).toBeVisible();
      await expect(page.getByRole("heading", { name: words.topology })).toBeVisible();
      await expect(page.getByText(words.rating).first()).toBeVisible();
    });
  });

test("a chosen language stays through links, reload and a shared address", async ({ page }) => {
  await page.goto(demo());
  await page.getByRole("link", { name: "Deutsch" }).click();
  await expect(page).toHaveURL(/lang=de/);
  await expect(page.locator("html")).toHaveAttribute("lang", "de");
  await page.getByRole("link", { name: "Vorfälle", exact: true }).first().click();
  await expect(page).toHaveURL(/\/incidents\?lang=de$/);
  await expect(page.getByRole("heading", { name: "Vorfälle", exact: true })).toBeVisible();
  await expect(page.getByRole("status").first()).toHaveText(/^Zeigt 1–25/);
  // What the service names reads in German; its prose stays as it was sent, marked English.
  await expect(page.getByRole("heading", { name: "Kommunikationsausfall" })).toBeVisible();
  await page.reload();
  await expect(page.getByRole("heading", { name: "Vorfallregister" })).toBeVisible();
  // The register is searched in the service's own words, whichever language typed them.
  await page.getByRole("searchbox").fill("Leistungsbegrenzung");
  await page.getByRole("searchbox").press("Enter");
  await expect(page).toHaveURL(/q=Power\+limit/);
  await expect(page.getByRole("searchbox")).toHaveValue("Leistungsbegrenzung");
  await page.getByRole("link", { name: "English" }).click();
  await expect(page.getByRole("heading", { name: "Incident register" })).toBeVisible();
  await expect(page.getByRole("searchbox")).toHaveValue("Power limit");
});

test("an unknown language in the address falls back to the browser's", async ({ page }) => {
  await page.goto(`${demo()}/?lang=%3Cscript%3E`);
  await expect(page.locator("html")).toHaveAttribute("lang", "en");
  await expect(page.locator("script")).toHaveCount(1);
});

test("text from the service and the address stays text, under a policy without inline code", async ({
  page,
}) => {
  const violations: string[] = [];
  page.on("console", (message) => {
    if (/Content Security Policy/.test(message.text())) violations.push(message.text());
  });
  const markup = '<img src=x onerror="document.title=1">';
  await page.route("**/api/v1/incidents?*", async (route) => {
    const response = await route.fetch({ url: `${demo()}/api/v1/incidents?q=H304c` });
    const list = await response.json();
    for (const item of list.items) Object.assign(item, { title: markup, outcome: markup });
    await route.fulfill({ response, json: list });
  });
  for (const lang of ["en", "de"]) {
    const response = await page.goto(`${demo()}/incidents?${new URLSearchParams({ q: markup, lang })}`);
    const policy = response?.headers()["content-security-policy"] ?? "";
    expect(policy).toContain("default-src 'none'");
    expect(policy).not.toContain("unsafe");
    await expect(page.getByRole("status").filter({ hasText: markup })).toBeVisible();
    await expect(page.locator(".rows a").first()).toContainText(`${markup} ${markup}`);
    await expect(page.getByRole("banner")).toContainText("A & B <Nord>");
    await expect(page.locator("img, main script")).toHaveCount(0);
  }
  expect(violations).toEqual([]);
});

test.describe("by keyboard alone", () => {
  test("g and a letter open an area, and typing is never taken over", async ({ page }) => {
    await page.goto(demo());
    await expect(page.getByRole("heading", { name: "Feeder topology" })).toBeVisible();
    // The second key counts within 1.5 s, which a busy machine can miss.
    await expect(async () => {
      await page.keyboard.press("g");
      await page.keyboard.press("i");
      await expect(page).toHaveURL(/\/incidents$/, { timeout: 1000 });
    }).toPass();
    await expect(page.locator("#workspace")).toBeFocused();
    await page.keyboard.press("/");
    const search = page.getByLabel("Search incidents");
    await expect(search).toBeFocused();
    await page.keyboard.type("gm?/");
    await expect(search).toHaveValue("gm?/");
    await expect(page).toHaveURL(/\/incidents$/);
    await expect(page.getByRole("dialog")).toHaveCount(0);
  });

  test("arrows walk the register, Enter opens and Escape returns to the row", async ({ page }) => {
    await page.setViewportSize({ width: 320, height: 820 });
    await page.goto(`${demo()}/incidents`);
    const rows = page.locator(".rows a");
    await rows.first().focus();
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("ArrowUp");
    await expect(rows.nth(1)).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(page.locator("#incident-heading")).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(rows.nth(1)).toBeFocused();
  });

  test("the palette finds an area, an action on the page and a search", async ({ page }) => {
    await page.goto(demo());
    await expect(page.getByRole("heading", { name: "Feeder topology" })).toBeVisible();
    await page.keyboard.press("ControlOrMeta+k");
    const palette = page.getByRole("dialog", { name: "Commands and search" });
    const input = palette.getByRole("combobox");
    await expect(input).toBeFocused();
    await audit(page, "dialog");
    await input.fill("schem");
    await expect(palette.getByRole("option", { selected: true })).toContainText("Schematic");
    await page.keyboard.press("Enter");
    await expect(palette).toHaveCount(0);
    await expect(page.getByRole("button", { name: "Schematic" })).toHaveAttribute("aria-pressed", "true");
    await page.keyboard.press("ControlOrMeta+k");
    await input.fill("H304c");
    await page.keyboard.press("Enter");
    await expect(page).toHaveURL(/\/incidents\?q=H304c$/);
    await expect(page.getByRole("link", { name: /Power limit Confirmed H304c/ })).toBeVisible();
    await page.keyboard.press("ControlOrMeta+k");
    await page.keyboard.press("Escape");
    await expect(palette).toHaveCount(0);
    await page.keyboard.press("?");
    const keys = page.getByRole("dialog", { name: "Keys in this view" });
    await expect(keys).toContainText("Network overview");
    await audit(page, "dialog");
  });
});

test("the areas become a sheet at 320px and give the focus back", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 640 });
  await page.goto(demo());
  await expect(page.getByRole("navigation")).toHaveCount(0);
  const menu = page.getByRole("button", { name: "Open areas" });
  await menu.press("Enter");
  const sheet = page.getByRole("dialog", { name: "Operator workspace" });
  await expect(sheet.getByRole("link", { name: "Incidents" })).toBeVisible();
  await audit(page, "dialog");
  await page.keyboard.press("Escape");
  await expect(sheet).toHaveCount(0);
  await expect(menu).toBeFocused();
  await menu.click();
  await sheet.getByRole("button", { name: "Close" }).click();
  await expect(sheet).toHaveCount(0);
  await (await areas(page)).getByRole("link", { name: "Incidents" }).click();
  await expect(sheet).toHaveCount(0);
  await expect(page.getByRole("heading", { name: "Incident register" })).toBeVisible();
  await reflows(page);
});

test("a slow read stays quiet at first and then shows where content will stand", async ({ page }) => {
  let release = () => {};
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route("**/api/v1/feeder", async (route) => {
    await held;
    await route.continue();
  });
  await page.goto(demo());
  const skeleton = page.locator(".skeleton");
  expect(await skeleton.evaluate((bars) => getComputedStyle(bars).animationDelay)).toBe("0.3s");
  await expect(page.locator("main [aria-busy=true]")).toHaveCount(1);
  release();
  await expect(page.getByRole("heading", { name: "Feeder topology" })).toBeVisible();
  await expect(skeleton).toHaveCount(0);
});

async function landmarks(page: Page) {
  await expect(page.locator("h1")).toHaveCount(1);
  await expect(page.getByRole("main")).toHaveCount(1);
  await expect(page.getByRole("navigation")).toHaveCount(1);
}

for (const colorScheme of ["light", "dark"] as const)
  test.describe(`every route in ${colorScheme}`, () => {
    test.use({ colorScheme });
    test("has one frame and no accessibility violation", async ({ page }, info) => {
      test.setTimeout(90_000);
      const trend = process.env.FMS_TREND_URL ?? "";
      const partial = process.env.FMS_PARTIAL_URL ?? "";
      const manifest = info.outputPath("stations.json");
      const feeders = [{ id: "N-01", name: "Outgoing 1", origin: "/" }];
      writeFileSync(
        manifest,
        JSON.stringify({ version: 1, stations: [{ id: "N", name: "North station", feeders }] }),
      );
      const stations = await serve(["--demo", "--feeder", "N-01", "--stations", manifest], "audit");
      try {
        await page.setExtraHTTPHeaders({ Authorization: "Bearer audit" });
        await telemetryPage(page);
        await page.route("**/api/v1/telemetry", (route) =>
          route.fulfill({ json: { ...initial, capture: "complete" } }),
        );
        for (const [address, ready] of [
          [`${trend}/`, "Recorded incidents"],
          [`${partial}/incidents`, "Feeder response"],
          [`${demo()}/master-data?q=H304c`, "Premises register"],
          [`${demo()}/configuration`, "Decision settings"],
          [`${demo()}/plants`, "Plant reviews"],
          [`${demo()}/plant-check?plant=PV-17`, "Linden solar park"],
          [`${demo()}/plant-check?plant=PV-17&demo=missing`, "Linden solar park"],
          [`${demo()}/control-profile`, "OpenADR rehearsal"],
          [`${demo()}/telemetry`, "Proposed limits"],
          [`${stations.url}/stations`, "North station"],
        ]) {
          await page.goto(address);
          await expect(page.getByRole("heading", { name: ready }).first()).toBeVisible();
          await landmarks(page);
          await audit(page);
        }
        // Withheld views carry their reason as the heading and offer no areas.
        await page.goto(`${demo()}/?head=${"0".repeat(64)}&input=log`);
        await expect(page.getByRole("heading", { name: "The replay has changed" })).toBeVisible();
        await expect(page.getByRole("navigation").getByRole("link")).toHaveCount(0);
        await audit(page);
      } finally {
        await stations.stop();
      }
    });
  });
