import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { createInterface } from "node:readline";
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";

test("open the original annual check and hand off a dated retest", async ({ browser }) => {
  const directory = await mkdtemp(resolve(tmpdir(), "fms-attempts-"));
  const fixtures = "../../services/fmsd/fixtures/plant-check";
  const original = JSON.parse(await readFile(resolve(fixtures, "no-response.json"), "utf8"));
  const retest = JSON.parse(await readFile(resolve(fixtures, "retest.json"), "utf8"));
  retest.id = "retry 2 & verified";
  retest.work_order = "https://example.test/orders/WO-2026-017";
  await writeFile(resolve(directory, "original.json"), JSON.stringify(original));
  await writeFile(resolve(directory, "retest.json"), JSON.stringify(retest));
  const neighbor = structuredClone(original);
  neighbor.plant.id = neighbor.instruction.plant_id = "PV-18";
  neighbor.work_order = "WO-2026-018";
  await writeFile(resolve(directory, "neighbor.json"), JSON.stringify(neighbor));
  const daemon = resolve("../../target/release", process.platform === "win32" ? "fmsd.exe" : "fmsd");
  const server = spawn(daemon, ["serve", "--plant-check-dir", directory, "--port", "0"], {
    env: { ...process.env, FMS_REVIEW_TOKEN: "history-browser" },
    stdio: ["ignore", "ignore", "pipe"],
  });
  const stopped = once(server, "exit");
  const options = {
    httpCredentials: { username: "operator", password: "history-browser" },
    permissions: ["clipboard-read", "clipboard-write"],
    viewport: { width: 320, height: 820 },
  };
  const session = await browser.newContext(options);
  const recipient = await browser.newContext(options);
  try {
    const banner = await createInterface({ input: server.stderr })[Symbol.asyncIterator]().next();
    const base = banner.value?.match(/http:\/\/127\.0\.0\.1:\d+/)?.[0];
    if (!base) throw Error(`Private history did not start: ${banner.value}`);
    const page = await session.newPage();
    const evidenceReads: string[] = [];
    page.on("request", (req) => {
      if (new URL(req.url()).pathname === "/api/v1/plant-check") evidenceReads.push(req.url());
    });
    await page.goto(base);
    const fleet = page.getByRole("navigation", { name: "Available plants" });
    await expect(fleet.getByRole("link")).toHaveCount(2);
    await fleet.getByRole("searchbox").fill("WO-2026-017");
    await expect(fleet.getByRole("link")).toHaveCount(1);
    const result = fleet.getByRole("link", { name: /PV-17.*2 attempts/ });
    await result.press("Enter");
    const list = page.getByRole("list", { name: "Recorded attempts" });
    const links = list.getByRole("link");
    await expect(links).toHaveCount(2);
    await expect(links.first()).toContainText("Retest");
    await expect(links.first()).toContainText("23 Jul 2026");
    await expect(links.first()).toContainText("WO-2026-017");
    await expect(links.last()).toContainText("No measured response");
    await expect(links.last()).toContainText("Feed-in retrieval · Retrieved");
    expect(evidenceReads).toHaveLength(0);
    expect(await page.evaluate(() => document.body.scrollWidth <= innerWidth)).toBe(true);
    const audit = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa"]).analyze();
    expect(audit.violations.map((issue) => issue.id)).toEqual([]);

    await links.last().press("Enter");
    await expect(page.locator(".plant-result")).toContainText("No measured response");
    await page.getByRole("button", { name: "Copy case link" }).click();
    const firstPin = new URL(await page.evaluate(() => navigator.clipboard.readText()));
    expect(firstPin.searchParams.get("attempt")).toBe(original.id);
    const second = await recipient.newPage();
    await second.goto(firstPin.href);
    await expect(second.locator(".plant-result")).toContainText("No measured response");
    await expect(second.getByRole("region", { name: "Actual feed-in retrieval" })).toContainText("meter-5");
    await expect(second.locator(".plant-mast")).toContainText(original.work_order);
    await page.getByRole("link", { name: "All attempts (2)" }).press("Enter");
    await expect(links.last()).toBeFocused();
    await links.first().press("Enter");
    await expect(page.locator(".plant-result")).toContainText("Measured response");
    await page.getByRole("button", { name: "Copy case link" }).click();
    const pin = new URL(await page.evaluate(() => navigator.clipboard.readText()));
    expect([...pin.searchParams.keys()]).toEqual(["plant", "attempt", "sha256"]);
    expect(pin.searchParams.get("attempt")).toBe(retest.id);
    await second.goto(pin.href);
    await expect(second.locator(".plant-mast")).toContainText(retest.id);
    await expect(second.locator(".plant-mast")).toContainText("WO-2026-017");
    await expect(second.getByRole("region", { name: "Actual feed-in retrieval" })).toContainText(
      "retest-meter-5",
    );
    await expect(second.locator("a[href^='https://example.test']")).toHaveCount(0);

    await page.goBack();
    await expect(links.first()).toBeFocused();
    await page.getByRole("link", { name: "Back to plant results" }).click();
    await expect(fleet.getByRole("searchbox")).toHaveValue("WO-2026-017");
    await expect(result).toBeFocused();

    await second.goto(`${base}/plant-check?plant=PV-17`);
    await expect(second.getByRole("list", { name: "Recorded attempts" }).getByRole("link")).toHaveCount(2);
    pin.searchParams.set("attempt", original.id);
    await second.goto(pin.href);
    await expect(second.getByRole("alert")).toContainText("original case");
    await expect(second.locator(".plant-result")).toHaveCount(0);
    const partial = new URL(firstPin);
    partial.searchParams.delete("attempt");
    await second.goto(partial.href);
    await expect(second.getByRole("heading", { name: "Invalid case link" })).toBeVisible();
    pin.searchParams.append("attempt", retest.id);
    await second.goto(pin.href);
    await expect(second.getByRole("heading", { name: "Invalid case link" })).toBeVisible();
  } finally {
    await session.close();
    await recipient.close();
    server.kill();
    await stopped;
    await rm(directory, { recursive: true, force: true });
  }
});
