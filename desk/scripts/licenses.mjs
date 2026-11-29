import { readFile, writeFile } from "node:fs/promises";

const packages = ["react", "react-dom", "scheduler", "tailwindcss", "@fontsource-variable/geist"];
const notices = await Promise.all(
  packages.map(async (name) => [name, await readFile(`node_modules/${name}/LICENSE`, "utf8")].join("\n")),
);
await writeFile("dist/assets/licenses.txt", notices.join("\n\n"));
