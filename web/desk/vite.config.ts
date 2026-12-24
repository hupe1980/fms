import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";

/** The component gallery, on the development server only: the build has one page, the desk. */
const gallery: Plugin = {
  name: "gallery",
  apply: "serve",
  configureServer(server) {
    server.middlewares.use((req, _res, next) => {
      if (req.url?.split("?")[0] === "/dev/gallery")
        req.url = req.url.replace("/dev/gallery", "/gallery.html");
      next();
    });
  },
};

export default defineConfig({
  plugins: [react(), tailwindcss(), gallery],
  server: {
    host: "127.0.0.1",
    // The gallery draws the plant cases the service is tested with.
    fs: { allow: ["../.."] },
    proxy: { "/api": { target: process.env.FMS_DESK_API ?? "http://127.0.0.1:8787", changeOrigin: true } },
  },
  build: {
    modulePreload: false,
    assetsInlineLimit: 0,
    rolldownOptions: {
      output: {
        entryFileNames: "assets/desk.js",
        assetFileNames: (asset) =>
          asset.names.some((n) => n.endsWith(".css")) ? "assets/desk.css" : "assets/[name][extname]",
      },
    },
  },
});
