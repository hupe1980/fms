import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";

const remoteId = "A & B <Nord>";

function capacityStations() {
  return Array.from({ length: 256 }, (_, n) => ({
    id: `ST-${n + 1}`,
    name: n % 2 ? "South district" : "North district",
    feeders: Array.from({ length: 4 }, (_, i) => ({
      id: n === 255 && i === 3 ? remoteId : `F-${n + 1}-${i + 1}`,
      name: "Outgoing 1",
      origin: n === 255 && i === 3 ? process.env.FMS_DEMO_URL : `https://f-${n + 1}-${i + 1}.example`,
    })),
  }));
}

async function startDirectory(expectedId = remoteId, stations?: ReturnType<typeof capacityStations>) {
  const temp = await mkdtemp(join(tmpdir(), "fms-stations-"));
  const manifest = join(temp, "stations.json");
  const data = {
    version: 1,
    stations: stations ?? [
      { id: "N", name: "North station", feeders: [{ id: "N-01", name: "Outgoing 1", origin: "/" }] },
      {
        id: "S",
        name: "South station",
        feeders: [{ id: expectedId, name: "Outgoing 1", origin: process.env.FMS_DEMO_URL }],
      },
      {
        id: "W",
        name: "West station",
        feeders: [{ id: "North", name: "Private desk", origin: process.env.FMS_EXPORT_URL }],
      },
      {
        id: "E",
        name: "East station",
        feeders: Array.from({ length: 25 }, (_, n) => ({
          id: `E-${n}`,
          name: "Outgoing 1",
          origin: `https://east-${n}.example`,
        })),
      },
    ],
  };
  await writeFile(manifest, JSON.stringify(data));
  const proc = spawn(
    resolve("../../target/release/fmsd"),
    ["serve", "--demo", "--feeder", "N-01", "--stations", manifest, "--port", "0"],
    {
      env: { ...process.env, FMS_REVIEW_TOKEN: "directory-browser-test" },
      stdio: ["ignore", "ignore", "pipe"],
    },
  );
  const stopped = once(proc, "exit");
  const close = async () => {
    proc.kill();
    await stopped;
    await rm(temp, { recursive: true, force: true });
  };
  const first = await createInterface({ input: proc.stderr })[Symbol.asyncIterator]().next();
  const url = first.value?.match(/http:\/\/127\.0\.0\.1:\d+/)?.[0];
  if (!url) {
    await close();
    throw Error(`Could not start directory: ${first.value}`);
  }
  return {
    url,
    close,
    credentials: { origin: url, username: "operator", password: "directory-browser-test" },
  };
}

test("find a feeder at another station by keyboard and return to the search", async ({ browser }) => {
  const desk = await startDirectory();
  const context = await browser.newContext({
    httpCredentials: desk.credentials,
    viewport: { width: 320, height: 800 },
  });
  try {
    const page = await context.newPage();
    await page.goto(desk.url);
    await page.getByRole("link", { name: "Station directory" }).click();
    await expect(page.getByRole("status")).toContainText("1–25 of 28");
    await page.getByRole("link", { name: "Next page" }).click();
    await page.reload();
    await expect(page.getByRole("status")).toContainText("26–28 of 28");
    const search = page.getByRole("searchbox");
    await search.fill("absent");
    await search.press("Enter");
    await expect(page.getByRole("heading", { name: "No matching feeders" })).toBeVisible();
    await page.getByRole("link", { name: "Clear search" }).click();
    await expect(search).toHaveValue("");
    await page.goBack();
    await expect(search).toHaveValue("absent");
    await expect(page.getByRole("heading", { name: "No matching feeders" })).toBeVisible();
    await page.goForward();
    await expect(search).toHaveValue("");
    await search.fill("south outgoing");
    await search.press("Enter");
    const link = page.getByRole("link", { name: "Open Outgoing 1, A & B <Nord>, at South station, S" });
    await expect(link).toBeVisible();
    const issues = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa"]).analyze();
    expect(issues.violations.map((issue) => issue.id)).toEqual([]);
    expect(await page.evaluate(() => document.body.scrollWidth <= innerWidth)).toBe(true);
    const navigation = page.waitForRequest(
      (req) => req.isNavigationRequest() && req.url().startsWith(process.env.FMS_DEMO_URL ?? "missing"),
    );
    await page.keyboard.press("Tab");
    await page.keyboard.press("Tab");
    await expect(link).toBeFocused();
    await page.keyboard.press("Enter");
    const headers = await (await navigation).allHeaders();
    expect(headers.authorization).toBeUndefined();
    expect(headers.referer).toBeUndefined();
    await expect(page.getByRole("heading", { name: remoteId, exact: true })).toBeVisible();
    await page.goBack();
    await expect(search).toHaveValue("south outgoing");
    await expect(link).toBeFocused();
  } finally {
    await context.close();
    await desk.close();
  }
});

test("jump to the last result page of a full station directory and resume the exact feeder", async ({
  browser,
}) => {
  const desk = await startDirectory(remoteId, capacityStations());
  const context = await browser.newContext({
    httpCredentials: desk.credentials,
    viewport: { width: 320, height: 800 },
  });
  try {
    const page = await context.newPage();
    await page.goto(`${desk.url}/stations`);
    const count = page.getByRole("status");
    await expect(count).toContainText("1–25 of 1024 feeders");
    const pages = page.getByRole("combobox", { name: "Station results page" });
    await expect(pages.getByRole("option")).toHaveCount(41);
    const feederLinks = page.getByRole("link", { name: /^Open .+ at .+/ });
    await expect(feederLinks).toHaveCount(25);
    await pages.selectOption("41");
    await expect(count).toHaveText("Showing 1001–1024 of 1024 feeders");
    await expect(feederLinks).toHaveCount(24);
    const search = page.getByRole("searchbox");
    await search.fill("south outgoing");
    await search.press("Enter");
    await expect(count).toContainText("1–25 of 512 feeders");
    await pages.selectOption("21");
    await expect(count).toContainText("501–512 of 512 feeders");
    await expect(feederLinks).toHaveCount(12);
    const chosen = page.getByRole("link", {
      name: `Open Outgoing 1, ${remoteId}, at South district, ST-256`,
    });
    await chosen.press("Enter");
    await expect(page.getByRole("heading", { name: remoteId, exact: true })).toBeVisible();
    await page.goBack();
    await expect(search).toHaveValue("south outgoing");
    await expect(pages).toHaveValue("21");
    await expect(chosen).toBeFocused();
    await page.getByRole("link", { name: "Previous page" }).press("Enter");
    await expect(count).toHaveText("Showing 476–500 of 512 feeders");
    await expect(count).toBeFocused();
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
    await page.getByRole("link", { name: "Network overview" }).click();
    await expect(page.getByRole("heading", { name: "N-01", exact: true })).toBeVisible();
  } finally {
    await context.close();
    await desk.close();
  }
});

test("a changed assignment withholds evidence and private destinations enforce their own credential", async ({
  browser,
  request,
}) => {
  const desk = await startDirectory("retired-feeder");
  const context = await browser.newContext({ httpCredentials: desk.credentials });
  try {
    const page = await context.newPage();
    await page.goto(`${desk.url}/stations?q=south`);
    await page.getByRole("link", { name: /retired-feeder/ }).click();
    await expect(page.getByRole("heading", { name: "Feeder selection mismatch" })).toBeVisible();
    await expect(page.getByRole("alert")).toContainText(remoteId);
    await expect(page.getByRole("heading", { name: "Feeder topology" })).toHaveCount(0);
    await page.getByRole("button", { name: "Go back" }).click();
    await expect(page.getByRole("searchbox")).toHaveValue("south");
    await page.getByRole("searchbox").fill("west");
    await page.getByRole("searchbox").press("Enter");
    const target = await page.getByRole("link", { name: /Open Private desk/ }).getAttribute("href");
    if (!target) throw Error("Missing private destination");
    const challenge = await request.get(target, {
      headers: { Authorization: "Bearer directory-browser-test" },
    });
    expect(challenge.status()).toBe(401);
    expect(challenge.headers()["www-authenticate"]).toContain("Basic");
    const destination = await browser.newContext({
      httpCredentials: {
        origin: new URL(target).origin,
        username: "operator",
        password: "local-browser-test",
      },
    });
    try {
      const privatePage = await destination.newPage();
      await privatePage.goto(target);
      await expect(privatePage.getByRole("heading", { name: "North", exact: true })).toBeVisible();
    } finally {
      await destination.close();
    }
  } finally {
    await context.close();
    await desk.close();
  }
});

test("a selected feeder remains hidden until its identity can be read", async ({ page }) => {
  const url = new URL(process.env.FMS_DEMO_URL ?? "");
  url.searchParams.set("feeder", remoteId);
  await page.route("**/api/v1/feeder", (route) => route.fulfill({ status: 503 }), { times: 1 });
  await page.goto(url.href);
  await expect(page.getByRole("alert")).toContainText("503");
  await expect(page.getByRole("heading", { name: "Feeder topology" })).toHaveCount(0);
  await page.getByRole("button", { name: "Retry" }).click();
  await expect(page.getByRole("heading", { name: remoteId, exact: true })).toBeVisible();
  url.searchParams.append("feeder", remoteId);
  await page.goto(url.href);
  await expect(page.getByRole("heading", { name: "Invalid feeder selection" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Feeder topology" })).toHaveCount(0);
});
