import { useEffect, useMemo, useRef, useState } from "react";
import { Link, navigate, nodeUrl } from "./navigation";
import type { Schema } from "./read";

type Model = Schema["FeederModel"];
type Line = Model["grid"]["lines"][number];

function displayName(names: Record<string, string>, id: string) {
  return Object.hasOwn(names, id) ? names[id] : id;
}

function sectionCount(n: number) {
  return `${n} ${n === 1 ? "section" : "sections"}`;
}

// The server verifies a radial tree before serving a feeder. Compute subtree totals and
// schematic positions from its connections, independent of line order and asset naming.
function indexFeeder(model: Model) {
  const children = new Map<string, Line[]>();
  const parent = new Map<string, Line>();
  for (const line of model.grid.lines) {
    const siblings = children.get(line.from);
    if (siblings) siblings.push(line);
    else children.set(line.from, [line]);
    parent.set(line.to, line);
  }
  const nodes = new Map<
    string,
    { depth: number; row: number; sections: number; premises: number; local: number }
  >();
  let leafCount = 0;
  let maxDepth = 0;
  function visit(id: string, depth: number): { sections: number; premises: number } {
    const local = Object.hasOwn(model.premises_by_node, id) ? model.premises_by_node[id] : 0;
    let premises = local;
    let sections = 0;
    const first = leafCount;
    for (const line of children.get(id) ?? []) {
      const below = visit(line.to, depth + 1);
      sections += 1 + below.sections;
      premises += below.premises;
    }
    if (first === leafCount) leafCount++;
    const row = (first + leafCount - 1) / 2;
    nodes.set(id, { depth, row, sections, premises, local });
    maxDepth = Math.max(maxDepth, depth);
    return { sections, premises };
  }
  visit(model.grid.transformer.node, 0);
  function point(id: string) {
    const n = nodes.get(id);
    return {
      x: 10 + (300 * (n?.depth ?? 0)) / Math.max(1, maxDepth),
      y: leafCount === 1 ? 50 : 8 + (84 * (n?.row ?? 0)) / (leafCount - 1),
    };
  }
  function segment(line: Line) {
    const a = point(line.from),
      b = point(line.to);
    const turn = a.x + (b.x - a.x) * 0.4;
    return `M${a.x} ${a.y}H${turn}V${b.y}H${b.x}`;
  }
  const dots = Array.from(nodes.keys(), (id) => {
    const { x, y } = point(id);
    return `M${x} ${y}h0.01`;
  }).join(" ");
  return { children, parent, nodes, point, segment, dots, drawing: model.grid.lines.map(segment).join(" ") };
}
type Index = ReturnType<typeof indexFeeder>;

function AssetSearch({ model }: { model: Model }) {
  const [query, setQuery] = useState("");
  const term = query.trim().toLowerCase();
  const { grid } = model;
  const assets = [
    { id: grid.transformer.id, node: grid.transformer.node },
    ...grid.lines.map((l) => ({ id: l.id, node: l.to })),
  ];
  const label = (id: string) => displayName(model.asset_names, id);
  const matches = term
    ? assets.filter((a) =>
        [a.id, a.node, label(a.id), label(a.node)].some((s) => s.toLowerCase().includes(term)),
      )
    : [];
  const exact = matches.filter((a) => a.id.toLowerCase() === term || a.node.toLowerCase() === term);
  const ordered = [...exact, ...matches.filter((a) => !exact.includes(a))];
  const first = useRef<HTMLAnchorElement>(null);
  return (
    <search className="asset-search">
      <form
        onSubmit={(e) => {
          e.preventDefault();
          const only = exact.length === 1 ? exact[0] : matches.length === 1 ? matches[0] : undefined;
          if (only) {
            setQuery("");
            navigate(nodeUrl(only.node));
          } else first.current?.focus();
        }}
      >
        <label htmlFor="network-query">Find a line or node</label>
        <input
          id="network-query"
          type="search"
          placeholder="Asset name or ID"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
      </form>
      {term && (
        <div className="asset-matches">
          <p role="status">
            {matches.length === 0
              ? "No matching asset."
              : matches.length > 8
                ? `Showing 8 of ${matches.length} matches. Refine your search.`
                : `${matches.length} matching ${matches.length === 1 ? "asset" : "assets"}`}
          </p>
          <ul>
            {ordered.slice(0, 8).map((a, i) => (
              <li key={a.node}>
                <Link ref={i === 0 ? first : undefined} href={nodeUrl(a.node)}>
                  {label(a.id)} · {label(a.node)}
                  {(label(a.id) !== a.id || label(a.node) !== a.node) && (
                    <small className="asset-ids">
                      {a.id} → {a.node}
                    </small>
                  )}
                </Link>
              </li>
            ))}
          </ul>
        </div>
      )}
    </search>
  );
}

function Branches({ lines, index, names }: { lines: Line[]; index: Index; names: Record<string, string> }) {
  const [limit, setLimit] = useState(8);
  return (
    <>
      <ul className="feed-lines" aria-label="Outgoing lines">
        {lines.slice(0, limit).map((l) => {
          const child = index.nodes.get(l.to);
          return (
            <li key={l.id}>
              <Link href={nodeUrl(l.to)}>
                <strong>{displayName(names, l.id)}</strong>
                <span>
                  {displayName(names, l.from)} → {displayName(names, l.to)}
                </span>
                <small>{l.rating} kW rating</small>
                <span className="branch-size">
                  {sectionCount(1 + (child?.sections ?? 0))} · {child?.premises ?? 0} premises
                </span>
              </Link>
            </li>
          );
        })}
      </ul>
      {lines.length > limit && (
        <button type="button" className="more-branches" onClick={() => setLimit(limit + 8)}>
          Show {Math.min(8, lines.length - limit)} more of {lines.length} outgoing lines
        </button>
      )}
    </>
  );
}

export function Network({ model, node }: { model: Model; node: string | null }) {
  const index = useMemo(() => indexFeeder(model), [model]);
  const { grid } = model;
  const root = grid.transformer;
  const label = (id: string) => displayName(model.asset_names, id);
  const current = node ?? root.node;
  const selected = index.nodes.get(current);
  const heading = useRef<HTMLHeadingElement>(null);
  const previous = useRef(current);
  useEffect(() => {
    if (previous.current !== current) heading.current?.focus();
    previous.current = current;
  }, [current]);
  if (!selected)
    return (
      <section className="model-empty">
        <h2>Unknown electrical node</h2>
        <Link href="/">Return to the transformer</Link>
      </section>
    );
  const incoming = index.parent.get(current);
  const route: Line[] = [];
  for (let l = incoming; l; l = index.parent.get(l.from)) route.push(l);
  route.reverse();
  const lines = index.children.get(current) ?? [];
  const marker = index.point(current);
  const origin = index.point(root.node);
  return (
    <section className="model-section" aria-labelledby="network-title">
      <header className="section-head">
        <div>
          <h2 id="network-title">Feeder topology</h2>
          <p>
            {grid.lines.length} line sections · {index.nodes.size} nodes · {grid.v_nom_kv} kV
          </p>
        </div>
        <AssetSearch key={current} model={model} />
      </header>
      <div className="network-layout">
        <div className="network-drawing">
          {incoming && (
            <Link className="upstream" href={nodeUrl(incoming.from)}>
              ← Upstream to {label(incoming.from)}
            </Link>
          )}
          <div className="station">
            <div aria-hidden="true" className={incoming ? "bus-symbol" : "transformer-symbol"} />
            <div>
              <small>{incoming ? "Electrical node" : "Transformer"}</small>
              <h3 ref={heading} tabIndex={-1}>
                {label(incoming ? current : root.id)}
              </h3>
              <p>
                {incoming
                  ? `Supplied by ${label(incoming.id)}`
                  : `${root.rating} kW rating · Bus ${label(root.node)}`}
              </p>
            </div>
          </div>
          {lines.length ? (
            <Branches key={current} lines={lines} index={index} names={model.asset_names} />
          ) : (
            <p className="end-line">No downstream line sections in this model.</p>
          )}
        </div>
        <aside className="node-panel" aria-label="Selected node">
          <h3>{label(current)}</h3>
          <figure className="feeder-map">
            <svg
              viewBox="0 0 320 100"
              role="img"
              aria-label={`Whole feeder. Selected node ${label(current)} is ${selected.depth} line sections from transformer ${label(root.id)}.`}
            >
              <path d={index.drawing} className="map-grid" />
              <path d={index.dots} className="map-nodes" />
              <path d={route.map(index.segment).join(" ")} className="map-route" />
              <rect x={origin.x - 3} y={origin.y - 3} width="6" height="6" />
              <circle cx={marker.x} cy={marker.y} r="4" />
            </svg>
            <figcaption>
              {incoming
                ? `${sectionCount(selected.depth)} from ${label(root.id)}`
                : `Whole feeder · ${lines.length} outgoing lines`}
            </figcaption>
          </figure>
          {incoming && (
            <details key={current} className="supply-path">
              <summary>Supply path from {label(root.id)}</summary>
              <ol>
                <li>
                  <Link href={nodeUrl(root.node)}>
                    {label(root.id)} · {label(root.node)}
                  </Link>
                </li>
                {route.map((l) => (
                  <li key={l.id}>
                    <Link href={nodeUrl(l.to)} aria-current={l.to === current ? "location" : undefined}>
                      {label(l.id)} → {label(l.to)}
                    </Link>
                  </li>
                ))}
              </ol>
            </details>
          )}
          <dl className="setting-list">
            {label(current) !== current && (
              <>
                <dt>Node ID</dt>
                <dd>{current}</dd>
              </>
            )}
            {label(incoming?.id ?? root.id) !== (incoming?.id ?? root.id) && (
              <>
                <dt>{incoming ? "Incoming line ID" : "Transformer ID"}</dt>
                <dd>{incoming?.id ?? root.id}</dd>
              </>
            )}
            <dt>Premises at this node</dt>
            <dd>{selected.local}</dd>
            <dt>Premises further downstream</dt>
            <dd>{selected.premises - selected.local}</dd>
            {incoming && (
              <>
                <dt>Incoming line rating</dt>
                <dd>{incoming.rating} kW</dd>
              </>
            )}
          </dl>
          {selected.local ? (
            <Link href={`/master-data?${new URLSearchParams({ node: current })}`}>
              View premises at this node →
            </Link>
          ) : model.premises_count > 0 ? (
            <Link href="/master-data">Browse all {model.premises_count} premises →</Link>
          ) : null}
        </aside>
      </div>
    </section>
  );
}
