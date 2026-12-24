// What the tests share: the built programs, a started desk, and the audit every view must pass.
import { type ChildProcess, spawn } from "node:child_process";
import { once } from "node:events";
import { resolve } from "node:path";
import { createInterface } from "node:readline";
import AxeBuilder from "@axe-core/playwright";
import { expect, type Page } from "@playwright/test";

const bin = process.env.FMS_BIN_DIR ?? "../../target/release";
const program = (name: string) => resolve(bin, process.platform === "win32" ? `${name}.exe` : name);
export const fmsd = program("fmsd");
export const lab = program("fms-lab");

/** The feeder every shared replay is served under. */
export const demo = () => process.env.FMS_DEMO_URL ?? "";

/** Start `fmsd serve` and wait for the address it announces. */
export async function serve(args: string[], token = "") {
  const server: ChildProcess = spawn(fmsd, ["serve", ...args, "--port", "0"], {
    env: { ...process.env, FMS_REVIEW_TOKEN: token },
    stdio: ["ignore", "ignore", "pipe"],
  });
  const stopped = once(server, "exit");
  if (!server.stderr) throw Error("fmsd has no output to read");
  const first = await createInterface({ input: server.stderr })[Symbol.asyncIterator]().next();
  const url = String(first.value).match(/http:\/\/127\.0\.0\.1:\d+/)?.[0];
  if (!url) throw Error(`The desk did not start: ${first.value}`);
  return {
    url,
    stop: async () => {
      server.kill();
      await stopped;
    },
  };
}

/** No accessibility violation on the page as it stands. */
export async function audit(page: Page, include?: string) {
  const builder = new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]);
  const { violations } = await (include ? builder.include(include) : builder).analyze();
  expect(violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(", ")}`)).toEqual([]);
}

/** Nothing scrolls sideways. */
export const reflows = (page: Page) =>
  expect
    .poll(() => page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth))
    .toBe(true);

/** The desk's areas: the rail, or the sheet it becomes on a narrow screen. */
export async function areas(page: Page) {
  const nav = page.getByRole("navigation", { name: "Operator workspace" });
  if (!(await nav.isVisible())) await page.getByRole("button", { name: "Open areas" }).click();
  return nav;
}

/** The replay and live service embed the same shell; the replay has no /telemetry route. */
export const telemetryPage = (page: Page) =>
  page.route(
    (url) => url.pathname === "/telemetry",
    async (route) => route.fulfill({ response: await route.fetch({ url: demo() }) }),
  );
