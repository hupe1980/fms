import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { createServer } from "vite";

const demo = process.argv[2] ?? "feeder-trends";
const daemon = spawn("cargo", ["run", "-p", "fmsd", "--", "serve", "--demo", demo, "--port", "0"], {
  stdio: ["ignore", "inherit", "pipe"],
});
process.on("exit", () => daemon.kill());
process.on("SIGINT", () => process.exit(0));
process.on("SIGTERM", () => process.exit(0));
daemon.on("error", (err) => {
  console.error(err);
  process.exit(1);
});
daemon.on("exit", (code) => process.exit(code ?? 1));
for await (const line of createInterface({ input: daemon.stderr })) {
  console.log(line);
  const match = line.match(/^FMS operator workspace at (http:\/\/127\.0\.0\.1:\d+)\/$/);
  if (match) {
    process.env.FMS_DESK_API = match[1];
    const vite = await createServer({
      plugins: demo.startsWith("plant-")
        ? [
            {
              name: "plant-check-entry",
              configureServer(server) {
                server.middlewares.use((req, res, next) => {
                  if (req.url !== "/") return next();
                  res.writeHead(307, { Location: "/plant-check" });
                  res.end();
                });
              },
            },
          ]
        : [],
    });
    await vite.listen();
    vite.printUrls();
  }
}
