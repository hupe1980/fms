import { useEffect, useMemo, useRef, useState } from "react";
import { type Drawing, FeederFigure, geography, type Point } from "./FeederMap";
import { kw, number, quantity } from "./format";
import { Link, navigate, nodeUrl, path } from "./navigation";
import type { Schema } from "./read";
import { Button, Disclosure, Empty, Facts, Head, Onward, Panel, SearchField, walk } from "./ui";
import { t } from "./words";

type Model = Schema["FeederModel"];
type Line = Model["grid"]["lines"][number];
const SHOWN = 8;

const displayName = (names: Record<string, string>, id: string) =>
  Object.hasOwn(names, id) ? names[id] : id;
const sectionCount = (n: number) => t.network.sections(number(n), n === 1);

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
  const height = 140;
  const points = new Map<string, Point>();
  for (const [id, n] of nodes)
    points.set(id, {
      x: 12 + (296 * n.depth) / Math.max(1, maxDepth),
      y: leafCount === 1 ? height / 2 : 12 + ((height - 24) * n.row) / (leafCount - 1),
    });
  const schematic: Drawing = {
    width: 320,
    height,
    nodes: points,
    segment(line) {
      const a = points.get(line.from);
      const b = points.get(line.to);
      return a && b ? `M${a.x} ${a.y}H${a.x + (b.x - a.x) * 0.4}V${b.y}H${b.x}` : "";
    },
  };
  return { children, parent, nodes, schematic };
}
type Index = ReturnType<typeof indexFeeder>;

/** Jumps to a line or node by name or ID; Enter opens the only match, or walks into several. */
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
    <search className="relative w-full sm:w-72">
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
        <SearchField
          id="network-query"
          label={t.network.find}
          placeholder={t.network.findHint}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "ArrowDown") {
              e.preventDefault();
              first.current?.focus();
            }
          }}
        />
      </form>
      {term && (
        <div className="inset-x-0 z-10 mt-1 rounded-control border border-separator bg-surface-raised p-1 sm:absolute">
          <p role="status" className="px-2 py-1 text-callout text-text-2">
            {matches.length === 0
              ? t.network.noMatch
              : matches.length > SHOWN
                ? t.network.first8(number(matches.length))
                : t.network.matches(number(matches.length), matches.length === 1)}
          </p>
          <ul onKeyDown={walk}>
            {ordered.slice(0, SHOWN).map((a, i) => (
              <li key={a.node}>
                <Link
                  ref={i === 0 ? first : undefined}
                  href={nodeUrl(a.node)}
                  className="block rounded-control px-2 py-1.5 text-text no-underline hover:bg-fill focus-visible:-outline-offset-3"
                >
                  {label(a.id)} · {label(a.node)}
                  {(label(a.id) !== a.id || label(a.node) !== a.node) && (
                    <span className="block text-caption text-text-2">
                      {a.id} → {a.node}
                    </span>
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
  const [limit, setLimit] = useState(SHOWN);
  return (
    <div className="grid gap-2">
      <ul aria-label={t.network.outgoing} onKeyDown={walk} className="border-t border-separator">
        {lines.slice(0, limit).map((l) => {
          const child = index.nodes.get(l.to);
          return (
            <li key={l.id}>
              <Link
                href={nodeUrl(l.to)}
                className="flex items-center gap-3 border-b border-separator py-2 text-text no-underline hover:bg-fill hover:no-underline focus-visible:-outline-offset-3"
              >
                <span className="min-w-0 flex-1">
                  <strong className="font-semibold">{displayName(names, l.id)}</strong>{" "}
                  <span className="text-text-2">
                    {displayName(names, l.from)} → {displayName(names, l.to)}
                  </span>{" "}
                  <span className="block text-callout text-text-2">
                    {t.network.rating(kw(l.rating))} · {sectionCount(1 + (child?.sections ?? 0))} ·{" "}
                    {t.network.premises(number(child?.premises ?? 0))}
                  </span>
                </span>
              </Link>
            </li>
          );
        })}
      </ul>
      {lines.length > limit && (
        <div>
          <Button onClick={() => setLimit(limit + SHOWN)}>
            {t.network.more(number(Math.min(SHOWN, lines.length - limit)), number(lines.length))}
          </Button>
        </div>
      )}
    </div>
  );
}

export function Network({ model, params }: { model: Model; params: URLSearchParams }) {
  const node = params.get("node");
  const index = useMemo(() => indexFeeder(model), [model]);
  const map = useMemo(() => geography(model), [model]);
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
      <Panel>
        <Empty title={t.network.unknown}>
          <p>{t.network.unknownNext}</p>
          <Onward href="/">{t.network.toTransformer}</Onward>
        </Empty>
      </Panel>
    );
  const incoming = index.parent.get(current);
  const route: Line[] = [];
  for (let l = incoming; l; l = index.parent.get(l.from)) route.push(l);
  route.reverse();
  const lines = index.children.get(current) ?? [];
  const feedId = incoming?.id ?? root.id;
  return (
    <Panel aria-labelledby="network-title">
      <Head
        id="network-title"
        title={t.network.title}
        note={t.network.size(
          number(grid.lines.length),
          number(index.nodes.size),
          quantity(grid.v_nom_kv, "kV"),
        )}
      >
        <AssetSearch key={current} model={model} />
      </Head>
      <div className="grid gap-x-8 gap-y-5 lg:grid-cols-[minmax(0,1fr)_minmax(0,1fr)] xl:grid-cols-[minmax(0,5fr)_minmax(0,6fr)]">
        <div className="grid min-w-0 content-start gap-3">
          {incoming && (
            <Onward back href={nodeUrl(incoming.from)}>
              {t.network.upstream(label(incoming.from))}
            </Onward>
          )}
          <div className="station">
            <p className="text-callout text-text-2">{incoming ? t.network.node : t.network.transformer}</p>
            <h3 ref={heading} tabIndex={-1} className="text-title1 font-semibold">
              {label(incoming ? current : root.id)}
            </h3>
            <p className="text-text-2">
              {incoming
                ? t.network.suppliedBy(label(incoming.id))
                : t.network.busRating(kw(root.rating), label(root.node))}
            </p>
          </div>
          <aside
            className="node-panel grid content-start justify-items-start gap-3"
            aria-label={t.network.selected}
          >
            <Facts
              rows={[
                label(current) !== current && [t.network.nodeId, current],
                label(feedId) !== feedId && [incoming ? t.network.lineId : t.network.transformerId, feedId],
                !!incoming && [t.network.incoming, kw(incoming.rating)],
                [t.network.here, number(selected.local)],
                [t.network.downstream, number(selected.premises - selected.local)],
              ]}
            />
            {selected.local ? (
              <Onward href={path("/master-data", { node: current })}>{t.network.viewHere}</Onward>
            ) : model.premises_count > 0 ? (
              <Onward href="/master-data">{t.network.browse(number(model.premises_count))}</Onward>
            ) : null}
            {incoming && (
              <Disclosure key={current} className="supply-path" summary={t.network.path(label(root.id))}>
                <ol onKeyDown={walk} className="grid max-h-72 gap-1 overflow-y-auto">
                  <li>
                    <Link href={nodeUrl(root.node)}>
                      {label(root.id)} · {label(root.node)}
                    </Link>
                  </li>
                  {route.map((l) => (
                    <li key={l.id}>
                      <Link
                        href={nodeUrl(l.to)}
                        aria-current={l.to === current ? "location" : undefined}
                        className="aria-[current]:font-semibold"
                      >
                        {label(l.id)} → {label(l.to)}
                      </Link>
                    </li>
                  ))}
                </ol>
              </Disclosure>
            )}
          </aside>
          {lines.length ? (
            <Branches key={current} lines={lines} index={index} names={model.asset_names} />
          ) : (
            <p className="text-text-2">{t.network.end}</p>
          )}
        </div>
        <FeederFigure
          schematic={index.schematic}
          map={map}
          geographic={params.get("view") !== "schematic"}
          lines={grid.lines}
          route={route}
          current={current}
          root={root.node}
          label={t.network.depth(label(current), selected.depth, label(root.id))}
          caption={
            incoming
              ? t.network.from(sectionCount(selected.depth), label(root.id))
              : t.network.whole(number(lines.length))
          }
        />
      </div>
    </Panel>
  );
}
