# FMS operator desk

The React and TypeScript frontend embedded in `fmsd`, for the people who run a distribution grid. The service supplies feeder models, recording identities, measurements and incident evidence through its same-origin API. The desk shows them and decides nothing.

From the workspace root:

```sh
just desk         # Vite with a local service and a synthetic feeder
just desk-check   # generate API types, check, build and run Playwright
```

Use Node.js 22.12 or newer. The desk's own commands, from `web/desk/`:

| Command | What it does |
|---|---|
| `npm run generate` | Writes `src/schema.ts` from `services/fmsd/openapi.json` |
| `npm run check` | TypeScript, biome and the design lint |
| `npm run build` | Writes `dist/`, which `fmsd` embeds and git tracks |
| `npm test` | Builds the binaries and runs Playwright. `FMS_BIN_DIR` names a directory of built binaries for `npx playwright test` |
| `npm run screenshots` | Retakes the pictures in `site/static/images/` |

## Design

The desk follows the Open Utility Stack design.

- `src/design/stack.css` and `src/design/Icon.tsx` are copies of the stack's files. Do not edit them here: copy both together, then write their new SHA-256 sums into `scripts/design-lint.mjs`.
- `src/design/tokens.css` holds what only this desk needs: the layers of the feeder drawing and the shading of the charts.
- `src/ui.tsx` holds the shared parts. A state is always its word, its icon and its tint, through `Status`, `Notice` or `Outcome`.
- `src/desk.css` holds what utilities cannot say, mainly the SVG drawings and print.

The design lint (`scripts/design-lint.mjs`) fails on a raw colour, duration or font size, on a word or accessible name written in a component, on a number formatted outside `src/format.ts`, and on an edited copy of the stack's files.

The gallery shows every component in every state: run `npx vite` and open `/dev/gallery`. It is not part of the build.

## Words, numbers and times

`src/words.ts` holds every word on screen. German is the source and English is typed against the same keys. The language is `lang=de` or `lang=en` in the address, then the browser's language, then German. Text the service writes, such as a reason for a refusal, is shown as sent and marked as English. Known names, such as an incident's title, are translated.

`src/format.ts` formats every number and time. Times are Europe/Berlin and name their zone. The service's own timestamp shows on hover.

## Address and keyboard

Filters, selection, page and trend cursor live in the address, so Back, reload and a shared link all work. The desk checks a pinned link against the service's own identity before it shows any evidence, and withholds the view if they differ.

| Key | Action |
|---|---|
| `Ctrl`/`Cmd` + `K` | Find an area, an action on the page or a search |
| `/` | Search the page |
| `g`, then a letter | Open an area |
| Up and down arrows | Move in a list |
| `Esc` | Close or step back |
| `?` | Show the keys |

[Operator workflows](https://hupe1980.github.io/fms/docs/operator/) · [Shift handover exercises](https://hupe1980.github.io/fms/docs/desk-pilot/)
