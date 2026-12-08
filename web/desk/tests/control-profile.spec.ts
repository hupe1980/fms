import { spawnSync } from "node:child_process";
import { resolve } from "node:path";
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";

function rehearsal(missed = false): Buffer {
  const lab = resolve("../../target/release", process.platform === "win32" ? "fms-lab.exe" : "fms-lab");
  const result = spawnSync(lab, ["openadr-site-cap", ...(missed ? ["--missed"] : [])], { timeout: 30000 });
  expect(result.status, result.stderr.toString()).toBe(0);
  return result.stdout;
}
const file = (buffer: Buffer) => ({ name: "run.json", mimeType: "application/json", buffer });

test.use({ baseURL: process.env.FMS_DEMO_URL });
test("review measured and missed OpenADR responses from the lab at 320px", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 820 });
  await page.goto("/");
  const profile = page.getByRole("link", { name: "OpenADR rehearsal" });
  await profile.focus();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/\/control-profile$/);
  await page.reload();
  const picker = page.getByLabel("Open a rehearsal recording");
  const uploads: string[] = [];
  // Chromium may first fetch the embedded font when the recording adds meter text.
  // The header may ask again who is signed in. Neither request carries the recording.
  const allowed = ["/assets/geist-latin-wght-normal.woff2", "/api/v1/session"].map(
    (p) => new URL(p, page.url()).href,
  );
  page.on("request", (request) => {
    if (request.method() !== "GET" || !allowed.includes(request.url())) uploads.push(request.url());
  });
  for (const missed of [false, true]) {
    const record = rehearsal(missed);
    const expected = JSON.parse(record.toString("utf8"));
    await picker.setInputFiles(file(record));
    const evidence = page.getByRole("region", { name: "Control profile evidence" });
    await expect(
      evidence.getByRole("heading", { name: missed ? "Missed response" : "Within cap" }),
    ).toBeVisible();
    await expect(evidence.getByText("Event received", { exact: true })).toBeVisible();
    const rows = evidence.getByRole("listitem");
    await expect(rows).toHaveCount(3);
    for (const [index, reading] of expected.samples.entries()) {
      await expect(rows.nth(index).locator("time")).toHaveAttribute("datetime", reading.at);
      await expect(rows.nth(index)).toContainText(`${expected.target} · ${reading.target_kw} kW`);
      await expect(rows.nth(index)).toContainText(
        `${expected.comparison_target} · ${reading.comparison_kw} kW`,
      );
    }
    await expect(rows.nth(1)).toContainText(`Requested ceiling · ${expected.cap_kw} kW`);
    await expect(rows.nth(2)).toContainText("Target draw matches its baseline");
    const trace = evidence.getByText("Protocol identifiers and versions");
    await trace.focus();
    await page.keyboard.press("Enter");
    await expect(evidence.getByText(expected.event_id, { exact: true })).toBeVisible();
    await expect(evidence.getByText(expected.report_id, { exact: true })).toBeVisible();
    expect(await page.evaluate(() => document.body.scrollWidth <= innerWidth)).toBe(true);
  }
  const audit = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa"]).analyze();
  expect(audit.violations.map((violation) => violation.id)).toEqual([]);
  expect(uploads).toEqual([]);
});

test("invalid local recordings clear earlier readings and never earn a result", async ({ page }) => {
  await page.goto("/control-profile");
  const input = page.getByLabel("Open a rehearsal recording");
  const bytes = rehearsal();
  const valid = JSON.parse(bytes.toString("utf8"));
  const result = page.getByRole("region", { name: "Control profile evidence" });
  await input.setInputFiles(file(bytes));
  await expect(result).toBeVisible();
  for (const [name, buffer, message] of [
    ["truncated JSON", Buffer.from("{"), "invalid JSON"],
    ["oversized recording", Buffer.alloc(64 * 1024 + 1), "64 KiB"],
    ["unknown schema", Buffer.from('{"schema":"other"}'), "site-cap recording"],
    [
      "overlapping identities",
      Buffer.from(JSON.stringify({ ...valid, target: valid.comparison_target })),
      "identity",
    ],
    [
      "malformed release",
      Buffer.from(JSON.stringify({ ...valid, peer_version: "openadr latest" })),
      "version",
    ],
    ["malformed decoder", Buffer.from(JSON.stringify({ ...valid, peer_decoder: "flexibility" })), "version"],
    ["invalid receipt", Buffer.from(JSON.stringify({ ...valid, peer_status: "OK" })), "receipt"],
    [
      "invalid date",
      Buffer.from(JSON.stringify({ ...valid, end: "2026-02-30T12:00:00Z" })),
      "control window",
    ],
    [
      "inconsistent chronology",
      Buffer.from(JSON.stringify({ ...valid, samples: valid.samples.toReversed() })),
      "paired meter readings",
    ],
  ] as const) {
    await test.step(name, async () => {
      await input.setInputFiles(file(buffer));
      await expect(page.getByRole("alert")).toContainText(message);
      await expect(result).toHaveCount(0);
    });
  }
  await input.setInputFiles(file(bytes));
  await expect(result).toBeVisible();
  await expect(page.getByRole("alert")).toHaveCount(0);
});
