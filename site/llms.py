#!/usr/bin/env python3
"""Write site/static/llms.txt (llmstxt.org) from the pages' front matter; `--check` fails when it is stale."""

import re
import sys
import tomllib
from pathlib import Path

SITE = Path(__file__).resolve().parent


def front(path: Path) -> dict:
    return tomllib.loads(path.read_text(encoding="utf-8").split("+++")[1])


def render() -> str:
    config = tomllib.loads((SITE / "config.toml").read_text(encoding="utf-8"))
    base = config["base_url"].rstrip("/")
    pages = sorted(
        ((front(p), p.stem) for p in (SITE / "content/docs").glob("*.md") if p.name != "_index.md" and not p.name.endswith(".de.md")),
        key=lambda fp: (fp[0].get("weight", 0), fp[0]["title"]),
    )
    out = [
        "# FMS",
        "",
        f"> {config['description']}",
        "",
        "FMS (Flexibilitätsmanagementsystem) is a deterministic decision core for distribution grid operators: "
        "it estimates a low-voltage feeder's state, limits controllable devices (heat pumps, wallboxes, storage) "
        "to the floors of BNetzA BK6-22-300 only when the grid needs it, and records every decision in a hash-chained "
        "evidence log. Rust crates `fms-core`, `fms`, `fms-adapters`, `fms-events`, `fms-service`; the `fmsd` edge "
        "service with an operator desk, REST, MCP (read and propose only) and signed webhooks.",
        "",
        "## Docs",
        "",
    ]
    out += [f"- [{f['title']}]({base}/docs/{stem}/): {f.get('description', '')}" for f, stem in pages]
    floor = front(SITE / "content/floor.md")
    out += [
        f"- [{floor['title']}]({base}/floor/): {floor.get('description', '')}",
        "",
        "## Questions",
        "",
    ]
    out += [f"- **{q['q']}** {q['a']}" for q in front(SITE / "content/_index.md")["extra"]["faq"]]
    out += [
        "",
        "## Optional",
        "",
        f"- [Deutsche Dokumentation]({base}/de/): the same pages in German",
        f"- [Source]({config['extra']['repo']}): MIT or Apache-2.0",
        "- [fms-core on crates.io](https://crates.io/crates/fms-core): the decision core as a library",
        "",
    ]
    return re.sub(r"[ \t]+\n", "\n", "\n".join(out))


if __name__ == "__main__":
    target = SITE / "static/llms.txt"
    text = render()
    if "--check" in sys.argv:
        if not target.exists() or target.read_text(encoding="utf-8") != text:
            sys.exit("site/static/llms.txt is stale — run `just site-data`")
    else:
        target.write_text(text, encoding="utf-8")
