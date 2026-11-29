# FMS operator desk

React, TypeScript and Tailwind CSS frontend embedded in `fmsd`. The service supplies feeder models, recording identities, measurements and incident evidence through its same-origin API.

From the workspace root:

```sh
just desk         # Vite with a local service and synthetic feeder
just desk-check   # Generate API types, check, build and run Playwright
```

Use Node.js 22.12 or newer. Edit `services/fmsd/openapi.json` for REST contract changes. Run `npm run generate` from `desk/` to update `src/schema.ts`. Define shared colors and typography in `src/style.css`. Vite compiles Tailwind utilities from the React source into `dist/assets/desk.css`, which ships with the service.

[Operator workflows](https://hupe1980.github.io/fms/docs/operator/) · [Shift handover exercises](https://hupe1980.github.io/fms/docs/desk-pilot/)

To refresh the screenshots in `site/static/images/` after a desk change, build the release binaries (`cargo build --release -p fmsd -p fms-lab`) and run `npm run screenshots`. It starts the bundled demos and a live IEC 62351-3 monitor and captures the documented states.
