import { useEffect, useRef, useState } from "react";
import { address, Link, navigate, nodeUrl, sameFeederSnapshot } from "./navigation";
import { type Schema, useRead } from "./read";

type Model = Schema["FeederModel"];
type View = Schema["FeederView"];
const format = new Intl.NumberFormat("en-GB", { maximumFractionDigits: 3 });
function path(base: string, fields: Record<string, string>) {
  const params = new URLSearchParams(Object.entries(fields).filter(([, v]) => v));
  return base + (params.size ? `?${params}` : "");
}

export function MissingModel() {
  return (
    <section className="model-empty">
      <h2>This evidence log has no feeder model</h2>
      <p>
        Open a feeder export with <code>fmsd serve --bundle FILE</code> to inspect its topology, registration
        and rule settings. The built-in demo includes a synthetic network.
      </p>
      <Link href="/incidents">Explore recorded incidents →</Link>
    </section>
  );
}

function SiteCard({
  site,
  source,
  selected,
}: {
  site: Schema["Premises"];
  source: View["source"];
  selected: boolean;
}) {
  const summary = useRef<HTMLElement>(null);
  useEffect(() => {
    if (selected) summary.current?.focus();
  }, [selected]);
  return (
    <details className="site-card" open={selected || undefined}>
      <summary ref={summary}>
        <b>{site.id}</b>
        <span>
          Node {site.node} · {site.devices.length} devices
        </span>
      </summary>
      <div className="site-inside">
        <p>Connection rating · {format.format(site.fuse_kw)} kW</p>
        <Link href={nodeUrl(site.node, source)}>Locate {site.node} on the feeder →</Link>
        <h3>Installed devices</h3>
        {site.devices.length ? (
          <ul>
            {site.devices.map((d) => (
              <li key={d.id}>
                <strong>{d.id}</strong> · {d.kind} · {format.format(d.nominal_kw)} kW · commissioned{" "}
                {d.commissioned}
              </li>
            ))}
          </ul>
        ) : (
          <p>No registered devices.</p>
        )}
        <h3>Control targets</h3>
        {site.targets.length ? (
          <ul>
            {site.targets.map((t) => (
              <li key={t.id}>
                <strong>{t.id}</strong> · {t.mode === "ems" ? "EMS" : "Direct"}
                {t.resource && ` · ${t.resource}`}
                <br />
                Members · {t.members.join(", ")}
              </li>
            ))}
          </ul>
        ) : (
          <p>No assigned targets.</p>
        )}
        <Link href={address(undefined, site.id, 0, 0, source)}>Find incidents for {site.id} →</Link>
      </div>
    </details>
  );
}

export function MasterData({
  model,
  source,
  params,
}: {
  model: Model;
  source: View["source"];
  params: URLSearchParams;
}) {
  const query = params.get("q") ?? "";
  const premises = params.get("premises") ?? "";
  const node = params.get("node") ?? "";
  const offset = Math.max(0, Number.parseInt(params.get("offset") ?? "0", 10) || 0);
  const [input, setInput] = useState(query);
  const fields = { q: query, node, premises };
  const result = useRead<Schema["PremisesPage"]>(
    path("/api/v1/premises", { ...fields, offset: String(offset) }),
  );
  const page = result.data?.page;
  return (
    <section className="model-section" aria-labelledby="inventory-title">
      <header className="section-head">
        <div>
          <h2 id="inventory-title">Premises register</h2>
          <p>
            {model.premises_count} premises · {model.device_count} installed devices
          </p>
        </div>
      </header>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          navigate(path("/master-data", { node, q: input.trim() }));
        }}
      >
        <label htmlFor="inventory-query">Search master data</label>
        <div className="flex items-stretch gap-2 [&_input]:flex-1 [&_button]:shrink-0">
          <input
            id="inventory-query"
            type="search"
            value={input}
            onChange={(e) => setInput(e.target.value)}
            placeholder="Premises, node, device, target or SR-ID"
          />
          <button type="submit">Search</button>
        </div>
      </form>
      {node && (
        <p className="node-filter">
          Node {node} · <Link href={path("/master-data", { q: query })}>Show all nodes</Link>
        </p>
      )}
      {premises && (
        <p className="node-filter">
          Premises {premises} · <Link href="/master-data">Show all premises</Link>
        </p>
      )}
      {result.error ? (
        <p role="alert">
          {result.error}{" "}
          <button type="button" onClick={result.retry}>
            Retry
          </button>
        </p>
      ) : result.data && !sameFeederSnapshot(result.data.source, source) ? (
        <p role="alert">
          The premises register belongs to a different feeder or replay. Reload the workspace.
        </p>
      ) : page ? (
        <>
          <p className="register-count" role="status">
            {page.items.length
              ? `${offset + 1}–${offset + page.items.length} of ${page.total} premises`
              : "No premises match this view."}
          </p>
          {page.items.map((site) => (
            <SiteCard key={site.id} site={site} source={source} selected={site.id === premises} />
          ))}
          <nav className="pages" aria-label="Premises pages">
            {offset > 0 && (
              <Link href={path("/master-data", { ...fields, offset: String(Math.max(0, offset - 25)) })}>
                ← Previous
              </Link>
            )}
            {page.next_offset !== null && (
              <Link href={path("/master-data", { ...fields, offset: String(page.next_offset) })}>Next →</Link>
            )}
          </nav>
        </>
      ) : (
        <p role="status">Loading premises…</p>
      )}
    </section>
  );
}

export function Configuration({ view }: { view: View }) {
  const c = view.model?.configuration;
  return (
    <section className="model-section" aria-label="Replay configuration">
      {c && (
        <div className="config-grid">
          <section>
            <h2>Feeder model</h2>
            <dl className="setting-list">
              <dt>Topology revision</dt>
              <dd>{c.topology_revision}</dd>
              <dt>Assignments revision</dt>
              <dd>{c.assignments_revision}</dd>
              <dt>Rule set</dt>
              <dd>{c.rule_set}</dd>
            </dl>
          </section>
          <section>
            <h2>Decision settings</h2>
            <dl className="setting-list">
              <dt>Loading trigger</dt>
              <dd>{format.format(c.trigger * 100)}%</dd>
              <dt>Simultaneous switching limit</dt>
              <dd>{format.format(c.max_switch_share * 100)}% of targets</dd>
              <dt>Maximum reading age</dt>
              <dd>{c.max_data_age_seconds} s</dd>
              <dt>Command duration</dt>
              <dd>{c.command_seconds} s</dd>
              <dt>Acknowledgement timeout</dt>
              <dd>{c.ack_seconds} s</dd>
              <dt>Maximum attempts</dt>
              <dd>{c.max_attempts}</dd>
            </dl>
          </section>
        </div>
      )}
      {!c && <MissingModel />}
      <section className="config-help">
        <h2>Review a configuration change</h2>
        <p>
          Edit a copy of the feeder export to change equipment, assignments or line ratings. Validate the
          revision and open it as a separate replay. The rule profile supplies the decision settings.
        </p>
        <pre>
          <code>{"fmsd commission feeder.json --on YYYY-MM-DD\nfmsd serve --bundle feeder.json"}</code>
        </pre>
        <p>
          Use the Berlin decision date for commissioning and set <code>FMS_REVIEW_TOKEN</code> before opening
          a private export.
        </p>
      </section>
    </section>
  );
}

export function Activity({ view }: { view: View }) {
  const counts = view.activity;
  const rows = Object.entries(counts).sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]));
  const max = rows[0]?.[1] ?? 1;
  return (
    <section className="model-section activity" aria-labelledby="activity-title">
      <h2 id="activity-title">Recorded incidents</h2>
      {view.featured_incident && (
        <p>
          <Link href={address(view.featured_incident, "", 0, 0, view.source)}>
            Investigate partial delivery →
          </Link>
        </p>
      )}
      {rows.length ? (
        <ul>
          {rows.map(([title, count]) => (
            <li key={title}>
              <Link href={address(undefined, title)}>{title}</Link>
              <meter aria-label={title} min={0} max={max} value={count} />
              <strong>{count}</strong>
            </li>
          ))}
        </ul>
      ) : (
        <p>No incident openings in this snapshot.</p>
      )}
    </section>
  );
}

const setupLabels: Record<string, string> = {
  feeders: "every outgoing LV feeder measured",
  transformer: "transformer measured",
  none: "no station measurement",
};
const requiredShare: Record<string, number> = { feeders: 0.15, transformer: 0.3, none: 0.7 };
const percent = new Intl.NumberFormat("en-GB", { style: "percent", maximumFractionDigits: 1 });

/** FNN Table 1: is the grid state determinable, and what is missing if not. */
export function Determinability({ view }: { view: View }) {
  const d = view.determinable;
  if (!d) return null;
  const required = d.required ?? requiredShare[d.setup] ?? 0;
  return (
    <section
      className={`model-section determinability ${d.determinable ? "met" : "unmet"}`}
      aria-labelledby="determinable-title"
    >
      <h2 id="determinable-title">
        {d.determinable ? "Grid state determinable" : "Grid state not determinable · nothing is limited"}
      </h2>
      <p>
        Station: {setupLabels[d.setup] ?? d.setup}. Connections with fresh gateway values:{" "}
        <strong>{percent.format(d.share)}</strong> of {percent.format(required)} required (VDE FNN
        Netzzustandsermittlung, Table 1).
      </p>
      <meter
        aria-label="Share of connections with fresh gateway values"
        min={0}
        max={1}
        low={required}
        optimum={1}
        value={d.share}
      />
      <p>
        Since <time dateTime={d.since}>{new Date(d.since).toLocaleString("en-GB")}</time> ·{" "}
        <Link href={`${address(undefined, "Grid state not determinable", 0, 0, view.source)}`}>
          evidence #{d.seq}
        </Link>
      </p>
    </section>
  );
}
