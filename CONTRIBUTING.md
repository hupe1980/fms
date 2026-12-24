# Contributing to fms

By opening a pull request, you license your contribution under the [Platform Contributor License Agreement](CLA.md).

## Before you open a pull request

```sh
just doctor   # which tools are missing, and where to get them
just ci       # everything CI runs
```

[AGENTS.md](AGENTS.md) holds the rules every change follows. Three matter most:

- What reaches a device is computed deterministically. No model's output becomes a limit, an order or a release.
- The evidence log is append-only. Nothing rewrites, truncates or repairs a record.
- A change to an allocation, a floor, a release or a command is marked ⚠ in [CHANGELOG.md](CHANGELOG.md), as is every breaking change.

Change the pages in `site/content/docs/`, English and German, together with the code they describe.

Report vulnerabilities privately as described in [SECURITY.md](SECURITY.md), never in an issue.
