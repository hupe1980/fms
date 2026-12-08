import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";

test("walk a private fleet by page, hand off a case and resume at the same row", async ({ browser }) => {
  const directory = await mkdtemp(join(tmpdir(), "fms-browser-fleet-"));
  const example = JSON.parse(
    await readFile("../../services/fmsd/fixtures/plant-check/response.json", "utf8"),
  );
  for (let i = 1; i <= 51; i++) {
    const number = String(i).padStart(2, "0");
    const id = `PV-${number}`;
    example.plant.id = id;
    example.plant.name = `North roof ${number}`;
    example.instruction.plant_id = id;
    await writeFile(join(directory, `${id}.json`), JSON.stringify(example));
  }
  const daemon = resolve("../../target/release", process.platform === "win32" ? "fmsd.exe" : "fmsd");
  const server = spawn(daemon, ["serve", "--plant-check-dir", directory, "--port", "0"], {
    env: { ...process.env, FMS_REVIEW_TOKEN: "fleet-browser" },
    stdio: ["ignore", "ignore", "pipe"],
  });
  const stopped = once(server, "exit");
  const context = await browser.newContext({
    httpCredentials: { username: "operator", password: "fleet-browser" },
    viewport: { width: 320, height: 820 },
    permissions: ["clipboard-read", "clipboard-write"],
  });
  try {
    const first = await createInterface({ input: server.stderr })[Symbol.asyncIterator]().next();
    const base = first.value?.match(/http:\/\/127\.0\.0\.1:\d+/)?.[0];
    if (!base) throw Error(`Fleet desk did not start: ${first.value}`);
    const page = await context.newPage();
    const evidenceReads: string[] = [];
    page.on("request", (request) => {
      if (new URL(request.url()).pathname === "/api/v1/plant-check") evidenceReads.push(request.url());
    });
    await page.goto(base);
    await expect(page).toHaveURL(`${base}/plants`);
    await expect(page.getByRole("heading", { name: "Plant reviews" })).toBeVisible();
    const list = page.getByRole("navigation", { name: "Available plants" });
    const count = list.getByRole("status");
    const links = list.getByRole("link");
    const search = list.getByRole("searchbox");
    await expect(count).toHaveText("1–25 of 51 plants");
    await expect(links).toHaveCount(25);
    await expect(links.first()).toContainText("PV-01");
    await search.fill("north roof");
    await expect(page).toHaveURL(/q=north\+roof/);
    await list.getByRole("button", { name: "Last page" }).press("Enter");
    await expect(count).toHaveText("51 of 51 plants");
    await expect(count).toBeFocused();
    await expect(list.getByRole("button", { name: "Next page" })).toBeDisabled();
    await expect(links).toHaveCount(1);
    await expect(links).toContainText("PV-51");
    await list.getByRole("button", { name: "First page" }).press("Enter");
    await expect(count).toHaveText("1–25 of 51 plants");
    await list.getByRole("button", { name: "Next page" }).press("Enter");
    await expect(count).toHaveText("26–50 of 51 plants");
    await expect(links.first()).toContainText("PV-26");
    await expect(links.last()).toContainText("PV-50");
    await page.reload();
    await expect(count).toHaveText("26–50 of 51 plants");
    const row = links.filter({ hasText: "PV-48" });
    expect(evidenceReads).toEqual([]);
    await row.press("Enter");
    await expect(page.getByRole("heading", { name: "North roof 48" })).toBeVisible();
    await page.getByRole("button", { name: "Copy case link" }).click();
    const pin = new URL(await page.evaluate(() => navigator.clipboard.readText()));
    expect([...pin.searchParams.keys()]).toEqual(["plant", "attempt", "sha256"]);
    expect(pin.searchParams.get("plant")).toBe("PV-48");
    await page.goBack();
    await expect(search).toHaveValue("north roof");
    await expect(count).toHaveText("26–50 of 51 plants");
    await expect(row).toBeFocused();
    await row.press("Enter");
    const back = page.getByRole("link", { name: "Back to plant results" });
    await back.click();
    await expect(row).toBeFocused();
    await expect(count).toHaveText("26–50 of 51 plants");
    await search.fill("pV-51");
    await expect(links).toHaveCount(1);
    await expect(links).toContainText("PV-51");
    await expect(count).toHaveText("1 matching plant");
    expect(await page.evaluate(() => document.body.scrollWidth <= innerWidth)).toBe(true);
    const audit = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa"]).analyze();
    expect(audit.violations.map((issue) => issue.id)).toEqual([]);
    await page.goto(pin.href);
    await expect(page.getByRole("heading", { name: "North roof 48" })).toBeVisible();
    pin.searchParams.set("sha256", "0".repeat(64));
    await page.goto(pin.href);
    await expect(page.getByRole("alert")).toContainText("original case");
    await page.getByRole("link", { name: "Choose a plant" }).click();
    await expect(list.getByRole("link")).toHaveCount(25);
    await expect(page).toHaveURL(`${base}/plants`);
    await expect(page.locator(".plant-mast")).toHaveCount(0);
  } finally {
    await context.close();
    server.kill();
    await stopped;
    await rm(directory, { recursive: true, force: true });
  }
});

test("a pending or failed directory search cannot substitute another plant", async ({ page }) => {
  const base = process.env.FMS_DEMO_URL ?? "";
  await page.goto(`${base}/plant-check?choose=1`);
  const list = page.getByRole("navigation", { name: "Available plants" });
  const search = list.getByRole("searchbox");
  let delivered = () => {};
  const delayed = new Promise<void>((resolve) => {
    delivered = resolve;
  });
  let release = () => {};
  const hold = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route("**/api/v1/plants?q=generation", async (route) => {
    await hold;
    await route.fulfill({ json: { plants: [], total: 2, matched: 0, offset: 0, next_offset: null } });
    delivered();
  });
  const sent = page.waitForRequest("**/api/v1/plants?q=generation");
  await search.fill("generation");
  await sent;
  await expect(list.getByRole("status")).toHaveText("Finding plants…");
  await expect(list.getByRole("link")).toHaveCount(0);
  await search.fill("storage");
  await expect(list.getByRole("link")).toHaveCount(1);
  await expect(list.getByRole("link")).toContainText("BESS-04");
  release();
  await delayed;
  await expect(list.getByRole("link")).toContainText("BESS-04");
  await expect(page.getByRole("navigation", { name: "Compare demo cases" })).toBeVisible();
  await page.route("**/api/v1/plants?q=PV-17", (route) => route.fulfill({ status: 503 }), { times: 1 });
  await search.fill("PV-17");
  await expect(list.getByRole("alert")).toContainText("Plant list unavailable");
  await expect(list.getByRole("link")).toHaveCount(0);
  await list.getByRole("button", { name: "Retry plant list" }).click();
  await expect(list.getByRole("link")).toContainText("PV-17");
});
