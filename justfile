# fms — task runner (https://just.systems)
#
# `just` on its own lists every recipe.

set shell := ["bash", "-uc"]

# Keep in sync with `rust-version` in Cargo.toml and the msrv job in .github/workflows/ci.yml.
msrv := "1.96"

version := `sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1`

# 📋 List all recipes
default:
    @just --list

# ✅ Everything CI runs, in CI order (the oracle needs `just venv` once)
ci: fmt-check lint purity desk-check test oracle msrv deny doc site-check
    @echo "✅ all checks passed"

# 🩺 Check the tools this workspace needs, with what to install when one is missing
doctor:
    #!/usr/bin/env bash
    set -u
    ok=0
    check() { if command -v "$1" >/dev/null; then printf '✅ %-8s %s\n' "$1" "$($1 --version 2>&1 | head -1)"; else printf '❌ %-8s %s\n' "$1" "$2"; ok=1; fi; }
    check cargo "install Rust {{msrv}} or newer: https://rustup.rs"
    check node "install Node.js 22.12 or newer (the desk)"
    check uv "install uv (the power-flow oracle, threatspec): https://docs.astral.sh/uv/"
    check zola "install Zola (the site): https://www.getzola.org"
    check docker "optional: install Docker for \`just demo\`"
    rustc --version | awk -v want={{msrv}} '{ split($2, v, "."); split(want, w, "."); if (v[1] < w[1] || (v[1] == w[1] && v[2] < w[2])) { print "❌ rustc " $2 " is older than " want; exit 1 } }' || ok=1
    exit $ok

# 🐳 The operator desk on a demo replay in a container: http://127.0.0.1:8787/ (`just demo build` builds the image here)
demo mode="pull":
    docker compose -f deploy/compose.yaml up --detach --wait {{ if mode == "build" { "--build" } else { "" } }}
    @echo "Open http://127.0.0.1:8787/ · metrics at http://127.0.0.1:9464/metrics · stop with: just demo-down"

# 🐳 Stop the demo
demo-down:
    docker compose -f deploy/compose.yaml down

# 🧑‍💻 The desk against a live fmsd with hot reload (alias of `just desk`)
dev demo="feeder-trends":
    just desk {{demo}}

# 🎨 Format
fmt:
    cargo fmt --all

# 🎨 Fail if anything is unformatted
fmt-check:
    cargo fmt --all --check

# 🔍 Clippy, warnings as errors
lint:
    cargo clippy --workspace --all-targets --all-features -- -D warnings

# 🧊 Enforce "no I/O, no clock, no unsafe" in the core
purity:
    #!/usr/bin/env bash
    set -uo pipefail
    core="units time model commission rules curtail grid held state command engine dispatch evidence congestion phases rotation delivery receipt merkle"
    fail=0
    for m in $core; do
        hits="$(grep -n -E 'SystemTime::now|Instant::now|Timestamp::now|Zoned::now|std::(fs|env|net|process|thread)|\bunsafe\b' "crates/fms-core/src/$m.rs" \
            | grep -vE ':[[:space:]]*(///|//!|//)' || true)"
        if [ -n "$hits" ]; then
            echo "❌ crates/fms-core/src/$m.rs reached for ambient state:" >&2
            echo "$hits" >&2
            fail=1
        fi
    done
    [ "$fail" -eq 0 ] && echo "🧊 pure: no clock, no I/O, no unsafe in the core"
    exit "$fail"

# 🧪 Every test, release mode (the reference days run several seeds), never stopping at the first failure
test:
    cargo test --workspace --release --all-features --no-fail-fast
    cargo test --release --locked -p fmsd --test replay_numbers
    python3 tests/edge_build.py
    cargo build --release --locked -p fms-lab
    python3 tests/review_service.py target/release/fmsd
    python3 tests/installed_examples.py target/release/fmsd
    python3 tests/msb_exchange.py target/release/fmsd target/release/fms-lab target/release/fms
    python3 tests/live_telemetry.py target/release/fmsd target/release/fms-lab
    python3 tests/failover.py target/release/fmsd target/release/fms-lab

# 🐍 A local Python with pandapower for the oracle (gitignored .venv)
venv:
    uv venv -q .venv
    uv pip install -q --python .venv/bin/python pandapower power-grid-model simbench

# ⚡ The estimator against pandapower's AC power flow — absence of pandapower is a failure
oracle:
    FMS_REQUIRE_ORACLES=1 cargo test --release -p fms-core --features sim --test grid_oracle -- --nocapture

# 🦀 Build on the minimum supported Rust version
msrv:
    rustup toolchain install {{msrv}} --profile minimal --no-self-update >/dev/null
    cargo +{{msrv}} check --workspace --all-features

# 📜 Licences, advisories, sources
deny:
    cargo deny check

# 📚 API docs, warnings as errors
doc:
    RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features

# 🌐 Regenerate the site's data from the library (chart, reference days, floor vectors)
site-data:
    FMS_UPDATE_SITE=1 cargo test --release -p fms-core --features sim --test site
    python3 site/llms.py

# 🌐 Fail if the site's data is stale, then build it
site-check:
    cargo test --release -p fms-core --features sim --test site
    python3 site/llms.py --check
    cd site && zola build

# 🌐 Serve the site locally with live reload
site:
    cd site && zola serve

# 📦 The crates as crates.io would get them: their file lists, then a build from only those files
publishable:
    cargo package -p fms-core -p fms-events -p fms-service -p fms-adapters -p fms --list --allow-dirty
    cargo publish -p fms-core -p fms-events -p fms-service -p fms-adapters -p fms --dry-run --allow-dirty

# 🍺 Render the Homebrew formula from fake checksums and syntax-check it — the tap job's rehearsal
formula:
    #!/usr/bin/env bash
    set -euo pipefail
    sums="$(mktemp)"
    for t in aarch64-apple-darwin aarch64-unknown-linux-musl x86_64-unknown-linux-musl; do
        printf '%064d  fms-v{{version}}-%s.tar.gz\n' 0 "$t" >> "$sums"
    done
    packaging/homebrew/formula.sh {{version}} "$sums" | ruby -c
    rm -f "$sums"

# 🗓  Run a reference day (or `all`) — e.g. `just sim cold-snap 3`
sim day="all" seed="1":
    cargo run --release --quiet -- sim {{day}} --seed {{seed}}

# 🔐 ThreatSpec gap check on every open feature with a threat model
threatspec:
    #!/usr/bin/env bash
    set -uo pipefail
    status=0
    for m in specs/*/threat-model.yaml; do
        [ -e "$m" ] || continue
        d="$(dirname "$m")"
        echo "== $d"
        .specify/extensions/threatspec/scripts/bash/threatspec.sh --feature-dir "$d" check | tail -12 || status=1
    done
    exit "$status"

# 🏷  Check that a release of the current version can be cut, then print the tag command
release-check: ci publishable formula
    #!/usr/bin/env bash
    set -euo pipefail
    grep -q "^## \[{{version}}\]" CHANGELOG.md || { echo "❌ CHANGELOG.md has no entry for {{version}}" >&2; exit 1; }
    if git rev-parse "v{{version}}" >/dev/null 2>&1; then echo "❌ tag v{{version}} exists" >&2; exit 1; fi
    echo "✅ ready: git tag -a v{{version}} -m 'v{{version}}' && git push origin v{{version}}"

# Start the operator desk with hot reload for a bundled demo.
desk $demo="feeder-trends":
    cd web/desk && npm ci && node scripts/dev.mjs "$demo"

# Measure authenticated plant search and evidence reads with a synthetic fleet.
fleet-check $plants="10000":
    cargo build --release --locked -p fmsd
    python3 tests/plant_fleet.py target/release/fmsd --plants "$plants"

# Reopen original annual checks by ticket after their retests, at the full file limit.
fleet-retest-check $plants="5000":
    cargo build --release --locked -p fmsd
    python3 tests/plant_fleet.py target/release/fmsd --retests --plants "$plants"

# Verify the API types, the design lint, the production bundle and every view in light and dark, in both languages.
desk-check:
    cd web/desk && npm ci && npm run generate && npm run check && npm run build
    cd web/desk && npx playwright install chromium && npm test

# Trace an FMS order through the released CLS.EEDI peer.
cls-eedi-check:
    cargo test --locked --release -p fms-lab --test cls_eedi --test openadr -- --nocapture

# Write the SimBench urban LV network as a topology-only desk example (requires just venv).
simbench-example out:
    .venv/bin/python scripts/simbench-feeder.py {{quote(out)}}
