import { spawnSync } from "node:child_process";
import { cpSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { catalogue, kindTerm, serviceTerm, speak } from "../src/words";

type Tree = { [key: string]: unknown };
const paths = (tree: Tree, at = ""): string[] =>
  Object.entries(tree).flatMap(([key, value]) =>
    typeof value === "object" && value !== null ? paths(value as Tree, `${at}.${key}`) : [`${at}.${key}`],
  );
// English is the service's own language, so it needs no translation of the service's names.
const service = /^\.(believed|titles|outcomes|master\.kinds)\./;

test("both languages say everything", () => {
  const german = paths(catalogue.de).filter((path) => !service.test(path));
  expect(paths(catalogue.en).filter((path) => !service.test(path))).toEqual(german);
  for (const words of Object.values(catalogue))
    for (const path of paths(words)) {
      const word = path
        .slice(1)
        .split(".")
        .reduce<unknown>((at, key) => (at as Tree)[key], words);
      expect(word, path).not.toBe("");
    }
});

test("a German word, or part of one, finds what the service calls it", () => {
  (globalThis as { document?: unknown }).document ??= { documentElement: {} };
  try {
    speak("de");
    for (const [typed, term] of [
      ["Leistungsbegrenzung", "Power limit"],
      ["begrenzung", "Power limit"],
      ["Ausfall", "Channel outage"],
      ["Engpass", "Shortfall"],
      // Three titles: what they share finds them all.
      ["Spannung", "voltage"],
      ["Veraltet", "Stale"],
      ["ONT", "ONT"],
      ["H304c", "H304c"],
    ])
      expect(serviceTerm(typed), typed).toBe(term);
    expect(kindTerm("Wärmepumpe", catalogue.de.master.kinds)).toBe("heat pump");
    expect(kindTerm("wärme", catalogue.de.master.kinds)).toBe("heat pump");
    expect(kindTerm("Erzeugung", catalogue.de.plants.kind)).toBe("generation");
    expect(kindTerm("PV-17", catalogue.de.plants.kind)).toBe("PV-17");
  } finally {
    speak("en");
  }
});

test("the desk uses every word of its catalogue", () => {
  const read = new Set<string>();
  const whole: string[] = [];
  for (const name of readdirSync("src").filter((n) => /\.tsx?$/.test(n) && n !== "words.ts")) {
    let source = readFileSync(join("src", name), "utf8");
    // `const words = t.plants` and `labels = words.facts` are the catalogue under a shorter name.
    const alias = /const (\w+) = (t(?:\.\w+)+|words\.\w+);/;
    for (let found = source.match(alias); found; found = source.match(alias)) {
      const [line, short, path] = found;
      const start = (found.index ?? 0) + line.length;
      // It holds until the next definition of the same name.
      const again = source.indexOf(`const ${short} = `, start);
      const end = again < 0 ? source.length : again;
      const scope = source.slice(start, end);
      source =
        source.slice(0, found.index) +
        scope.replaceAll(new RegExp(`(?<![.\\w])${short}(?=[.[])`, "g"), path) +
        source.slice(end);
    }
    for (const [, path, index] of source.matchAll(/(?<![.\w])t((?:\??\.\w+)+)(\[)?/g))
      if (index) whole.push(`${path}.`);
      else read.add(path);
  }
  // The keys of the areas and the wording by kind are walked as a whole.
  const unused = paths(catalogue.de).filter(
    (path) =>
      !whole.some((prefix) => path.startsWith(prefix)) &&
      ![...read].some((used) => used === path || used.startsWith(`${path}.`)),
  );
  expect(unused).toEqual([]);
});

test("the design lint fails on each thing it forbids", () => {
  const root = mkdtempSync(join(tmpdir(), "fms-desk-lint-"));
  const lint = () => {
    const run = spawnSync("node", ["scripts/design-lint.mjs"], {
      env: { ...process.env, FMS_DESK_ROOT: root },
      encoding: "utf8",
    });
    return { status: run.status, output: run.stdout + run.stderr };
  };
  try {
    cpSync("src/design", join(root, "src/design"), { recursive: true });
    expect(lint()).toMatchObject({ status: 0 });
    const planted = join(root, "src", "Planted.tsx");
    for (const [code, why] of [
      ['const a = <p style={{ color: "#a50016" }} />;', "raw colour"],
      ['const a = <p className="bg-red-500" />;', "raw colour"],
      ['const a = "all 200ms";', "raw duration"],
      ['const a = <p className="duration-200" />;', "raw duration"],
      ['const a = <p className="text-[13px]" />;', "off-ramp font size"],
      ['const a = <p className="text-lg" />;', "off-ramp font size"],
      ['const a = <p className="uppercase" />;', "outside the ramp"],
      ['const a = <button aria-label="Close" />;', "aria-label written in the component"],
      ["const a = <p>Closed</p>;", "outside the catalogue"],
      ['const a = <p>{"Closed"}</p>;', "outside the catalogue"],
      ["const a = (1.5).toFixed(1);", "use format.ts"],
    ]) {
      writeFileSync(planted, code);
      const { status, output } = lint();
      expect(status, code).toBe(1);
      expect(output).toContain(why);
    }
    rmSync(planted);
    const copy = join(root, "src/design/stack.css");
    const stack = readFileSync(copy, "utf8");
    writeFileSync(copy, stack.replace("--topbar: 52px", "--topbar: 53px"));
    expect(lint().output).toContain("stack.css: edited here");
    writeFileSync(copy, stack.replace(/\b[0-9a-f]{12}\b/, "0123456789ab"));
    expect(lint().output).toContain("different stamps");
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
