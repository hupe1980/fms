import { spawn, spawnSync } from "node:child_process";
import { X509Certificate } from "node:crypto";
import { once } from "node:events";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";

for (const withheld of [true, false]) {
  const outcome = withheld ? "Limit withheld" : "Limit unresolved";
  test(`inspect ${outcome} and its original receipt at 320px`, async ({ page }) => {
    const dir = await mkdtemp(join(tmpdir(), "fms-desk-"));
    const daemon = resolve("../../target/release", process.platform === "win32" ? "fmsd.exe" : "fmsd");
    const lab = resolve("../../target/release", process.platform === "win32" ? "fms-lab.exe" : "fms-lab");
    const log = join(dir, "queue.jsonl");
    try {
      const socket = createServer().listen(0, "127.0.0.1");
      await once(socket, "listening");
      const address = socket.address();
      socket.close();
      await once(socket, "close");
      if (!address || typeof address === "string") throw Error("Missing local callback port");
      const identities = join(dir, "identities");
      const setup = spawnSync(lab, ["msb-identities", "--out", identities], { encoding: "utf8" });
      expect(setup.status, setup.stderr).toBe(0);
      const role = join(identities, "controller");
      const fingerprint = new X509Certificate(await readFile(join(role, "peer.pem"))).fingerprint256
        .replaceAll(":", "")
        .toLowerCase();
      const run = spawnSync(
        lab,
        [
          "dispatch-demo",
          "--tls-dir",
          role,
          "--grid-result-age",
          withheld ? "301" : "30",
          "--evidence",
          log,
          "--msb-port",
          "1",
          "--callback-port",
          String(address.port),
        ],
        { env: { ...process.env, FMS_MSB_DEMO_TOKEN: "desk-test" }, encoding: "utf8", timeout: 10000 },
      );
      expect(run.status, run.stderr).toBe(1);
      expect(run.stderr).toContain(withheld ? "obtain a fresh determination" : "Local TLS exchange failed");
      const records = (await readFile(log, "utf8")).trim().split("\n");
      const last = JSON.parse(records[records.length - 1]);
      const server = spawn(daemon, ["serve", "--log", log, "--expect-head", last.hash, "--port", "0"], {
        env: { ...process.env, FMS_REVIEW_TOKEN: "timing-review" },
        stdio: ["ignore", "ignore", "pipe"],
      });
      const stopped = once(server, "exit");
      try {
        const lines = createInterface({ input: server.stderr });
        const first = await lines[Symbol.asyncIterator]().next();
        const url = first.value?.match(/http:\/\/127\.0\.0\.1:\d+/)?.[0];
        if (!url) throw Error("Review desk did not announce its URL");
        await page.setExtraHTTPHeaders({ Authorization: "Bearer timing-review" });
        await page.setViewportSize({ width: 320, height: 820 });
        await page.goto(new URL("/incidents", url).href);
        const row = page.getByRole("link", { name: new RegExp(`Power limit ${outcome} ems-1`, "i") });
        await row.focus();
        await page.keyboard.press("Enter");
        const section = page.getByRole("region", { name: "Development MSB exchange" });
        await expect(section.getByText(last.event.order_reference, { exact: true })).toBeVisible();
        await expect(section).toContainText("Grid result available");
        await expect(section).toContainText("300 s maximum");
        await expect(section).toContainText(
          withheld ? "obtain a fresh determination" : "No HTTP 202 receipt was recorded",
        );
        const certificate = section.getByText("Mutual TLS · configured MSB certificate");
        await certificate.focus();
        await page.keyboard.press("Enter");
        await expect(section.getByText(fingerprint)).toBeVisible();
        const source = section.getByRole("link", {
          name: withheld ? /Withheld before sending/ : /Outcome unresolved/,
        });
        await source.focus();
        await page.keyboard.press("Enter");
        await expect(page.locator("pre")).toContainText(`"stage": "${withheld ? "withheld" : "unresolved"}"`);
        await expect(page.getByRole("region", { name: "Command evidence" })).toContainText(
          withheld ? "Proposed limit" : "Requested limit",
        );
        expect(await page.evaluate(() => document.body.scrollWidth <= innerWidth)).toBe(true);
      } finally {
        server.kill();
        await stopped;
      }
    } finally {
      await rm(dir, { recursive: true, force: true });
    }
  });
}

for (const scenario of ["restored", "missing", "two-target"]) {
  test(`read the ${scenario} transformer response from the installed protocol rehearsal`, async ({
    page,
  }) => {
    test.setTimeout(60000);
    const dir = await mkdtemp(join(tmpdir(), "fms-control-loop-"));
    const daemon = resolve("../../target/release", process.platform === "win32" ? "fmsd.exe" : "fmsd");
    const lab = resolve("../../target/release", process.platform === "win32" ? "fms-lab.exe" : "fms-lab");
    try {
      const fixture = spawnSync(
        "python3",
        ["../../tests/msb_exchange.py", daemon, lab, "--desk-fixture", scenario, dir],
        { encoding: "utf8", timeout: 40000 },
      );
      expect(fixture.status, fixture.stderr).toBe(0);
      const server = spawn(daemon, ["serve", "--log", fixture.stdout.trim(), "--port", "0"], {
        env: { ...process.env, FMS_REVIEW_TOKEN: "loop-browser" },
        stdio: ["ignore", "ignore", "pipe"],
      });
      const stopped = once(server, "exit");
      try {
        const first = await createInterface({ input: server.stderr })[Symbol.asyncIterator]().next();
        const base = first.value?.match(/http:\/\/127\.0\.0\.1:\d+/)?.[0];
        if (!base) throw Error("Missing loop desk address");
        await page.setExtraHTTPHeaders({ Authorization: "Bearer loop-browser" });
        await page.setViewportSize({ width: 320, height: 820 });
        await page.goto(`${base}/incidents?q=ems-1`);
        await page
          .getByRole("link", { name: /Power limit.*ems-1/i })
          .first()
          .click();
        const panel = page.getByRole("region", { name: "Feeder response" });
        await expect(panel).toContainText("Engine ceiling · 7.56 kW");
        await expect(panel).toContainText("Peer reported success");
        await expect(panel).toContainText("Above rating");
        const end = panel.getByRole("listitem").last();
        if (scenario === "two-target") {
          await expect(panel.getByRole("listitem")).toHaveCount(2);
          const initial = panel.getByRole("listitem").first();
          const firstTarget = initial.locator(".response-target").filter({ hasText: "ems-1" });
          const secondTarget = initial.locator(".response-target").filter({ hasText: "ems-2" });
          await expect(firstTarget).toContainText("Protected floor · 7.56 kW");
          await expect(firstTarget).toContainText("Peer reported refusal");
          await expect(firstTarget).toContainText("MSB reason · unable");
          await expect(secondTarget).toContainText("Protected floor · 4.2 kW");
          await expect(secondTarget).toContainText("Peer reported success");
          await expect(end).toContainText("30.2 kW");
          await expect(end).toContainText("Above rating");
          await secondTarget.getByRole("link", { name: "ems-2", exact: true }).focus();
          await page.keyboard.press("Enter");
          await expect(page.locator(".detail-head .eyebrow")).toHaveText("ems-2");
          expect(new URL(page.url()).searchParams.get("q")).toBe("ems-1");
          await expect(page.getByRole("region", { name: "Development MSB exchange" })).toContainText(
            "Peer reported success",
          );
          await panel
            .getByRole("listitem")
            .first()
            .locator(".response-target")
            .filter({ hasText: "ems-1" })
            .getByRole("link", { name: /Peer reported refusal/ })
            .click();
          await expect(page.locator("pre")).toContainText('"resource": "C1137355923"');
          await expect(page.locator("pre")).toContainText('"stage": "reported-failure"');
          expect(new URL(page.url()).searchParams.get("q")).toBe("ems-1");
          expect(await page.evaluate(() => document.body.scrollWidth <= innerWidth)).toBe(true);
          const audit = await new AxeBuilder({ page })
            .include(".feeder-response")
            .withTags(["wcag2a", "wcag2aa", "wcag21aa"])
            .analyze();
          expect(audit.violations.map((v) => v.id)).toEqual([]);
          return;
        }
        await expect(end).toContainText(
          scenario === "missing" ? "Effect unknown" : "Engine released the ceiling",
        );
        await expect(end).toContainText(scenario === "missing" ? "No fresh reading" : "4 kW");
        expect(await page.evaluate(() => document.body.scrollWidth <= innerWidth)).toBe(true);
        const audit = await new AxeBuilder({ page })
          .include(".feeder-response")
          .withTags(["wcag2a", "wcag2aa", "wcag21aa"])
          .analyze();
        expect(audit.violations.map((issue) => issue.id)).toEqual([]);
        if (scenario === "restored") {
          await end.getByRole("link", { name: /Peer reported success/ }).click();
          await expect(page.locator("pre")).toContainText('"release": true');
          await expect(page.locator("pre")).toContainText('"stage": "reported-success"');
          const original = JSON.parse((await page.locator("pre").textContent()) ?? "");
          await expect(page.getByText(original.event.order_reference, { exact: true })).toBeVisible();
          await page.goBack();
        }
        await end
          .getByRole("link")
          .filter({ has: page.locator("time") })
          .focus();
        await page.keyboard.press("Enter");
        await expect(page.locator("pre")).toContainText("development-feeder-tick");
        await expect(page.locator(":focus")).toHaveText("Original evidence");
      } finally {
        server.kill();
        await stopped;
      }
    } finally {
      await rm(dir, { recursive: true, force: true });
    }
  });
}
