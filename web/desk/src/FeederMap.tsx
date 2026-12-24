import { distance } from "./format";
import { navigate, nodeUrl, setParams } from "./navigation";
import type { Schema } from "./read";
import { Segments } from "./ui";
import { t } from "./words";

type Model = Schema["FeederModel"];
type Line = Model["grid"]["lines"][number];
export type Point = { x: number; y: number };

/** One drawing of the feeder: where each node is, how a line runs, the whole network. */
export type Drawing = {
  width: number;
  height: number;
  nodes: Map<string, Point>;
  segment: (line: Line) => string;
  scale?: { length: number; metres: number };
};

const WIDTH = 320;
const PAD = 12;
const METRES_PER_DEGREE = 111_320;

/** A round scale-bar length (1, 2 or 5 × 10ⁿ metres) no longer than `metres`. */
function roundLength(metres: number) {
  const power = 10 ** Math.floor(Math.log10(metres));
  const step = [5, 2, 1].find((s) => s * power <= metres) ?? 1;
  return step * power;
}

/**
 * The feeder where it lies. Equipment only: the server places the transformer and every line
 * section, never a premises. A feeder spans a few kilometres at most, so longitude scaled by
 * the cosine of the mean latitude is true to shape; north is up.
 */
export function geography(model: Model): Drawing | null {
  const locations = model.locations;
  if (!locations || !Object.keys(locations).length) return null;
  const all = Object.values(locations).flat();
  const meanLat = all.reduce((sum, [, lat]) => sum + lat, 0) / all.length;
  const k = Math.cos((meanLat * Math.PI) / 180);
  const xs = all.map(([lon]) => lon * k);
  const ys = all.map(([, lat]) => -lat);
  const [minX, maxX, minY, maxY] = [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)];
  const spanX = Math.max(maxX - minX, 1e-6);
  const spanY = Math.max(maxY - minY, 1e-6);
  const height = Math.round(Math.min(220, Math.max(120, (WIDTH * spanY) / spanX)));
  const s = Math.min((WIDTH - 2 * PAD) / spanX, (height - 2 * PAD) / spanY);
  const offsetX = (WIDTH - s * spanX) / 2;
  const offsetY = (height - s * spanY) / 2;
  const round = (v: number) => Math.round(v * 100) / 100;
  const project = ([lon, lat]: [number, number]): Point => ({
    x: round(offsetX + (lon * k - minX) * s),
    y: round(offsetY + (-lat - minY) * s),
  });
  const nodes = new Map<string, Point>();
  const root = locations[model.grid.transformer.id]?.[0];
  if (root) nodes.set(model.grid.transformer.node, project(root));
  for (const line of model.grid.lines) {
    const route = locations[line.id];
    if (route?.length) nodes.set(line.to, project(route[route.length - 1]));
  }
  const pxPerMetre = s / METRES_PER_DEGREE;
  const metres = roundLength(WIDTH / 4 / pxPerMetre);
  return {
    width: WIDTH,
    height,
    nodes,
    segment: (line) =>
      (locations[line.id] ?? [])
        .map(project)
        .map((p, i) => `${i ? "L" : "M"}${p.x} ${p.y}`)
        .join(""),
    scale: { length: round(metres * pxPerMetre), metres },
  };
}

const dot = ({ x, y }: Point) => `M${x} ${y}h0.01`;

export function FeederFigure({
  schematic,
  map,
  lines,
  route,
  current,
  root,
  label,
  caption,
  geographic,
}: {
  schematic: Drawing;
  map: Drawing | null;
  lines: Line[];
  route: Line[];
  current: string;
  root: string;
  label: string;
  caption: string;
  geographic: boolean;
}) {
  const shown = map && geographic ? map : schematic;
  const place = (node: string) => shown.nodes.get(node) ?? { x: shown.width / 2, y: shown.height / 2 };
  const here = dot(place(current));
  /** A pointer picks the nearest node; the keyboard has the list of lines and the search. */
  function pick(event: React.PointerEvent<SVGSVGElement>) {
    const box = event.currentTarget.getBoundingClientRect();
    const at = {
      x: ((event.clientX - box.left) / box.width) * shown.width,
      y: ((event.clientY - box.top) / box.height) * shown.height,
    };
    let best: string | undefined;
    let nearest = 16;
    for (const [node, p] of shown.nodes) {
      const away = Math.hypot(p.x - at.x, p.y - at.y);
      if (away < nearest) [best, nearest] = [node, away];
    }
    if (best && best !== current) navigate(nodeUrl(best));
  }
  return (
    <figure className="feeder-map grid content-start gap-2">
      {map && (
        <Segments
          label={t.network.drawing}
          value={shown === map ? "map" : "schematic"}
          options={[
            ["map", t.network.map],
            ["schematic", t.network.schematic],
          ]}
          onChoose={(view) => setParams({ view: view === "map" ? undefined : view })}
        />
      )}
      <div className="relative">
        <svg
          viewBox={`0 0 ${shown.width} ${shown.height}`}
          role="img"
          aria-label={`${shown === map ? t.network.mapLabel : t.network.schematicLabel}. ${label}`}
          onPointerDown={pick}
          className="block w-full cursor-pointer rounded-control bg-bg"
        >
          <path d={lines.map(shown.segment).join(" ")} className="map-grid" />
          <path d={[...shown.nodes.values()].map(dot).join(" ")} className="map-nodes" />
          <path d={route.map(shown.segment).join(" ")} className="map-route" />
          <path d={dot(place(root))} className="map-root" />
          <path d={here} className="map-ring" />
          <path d={here} className="map-here" />
          {shown.scale && (
            <path d={`M${PAD} ${shown.height - 9}v3h${shown.scale.length}v-3`} className="map-bar" />
          )}
        </svg>
        {shown.scale && (
          <div aria-hidden="true" className="map-scale text-caption text-text-2">
            <span className="absolute top-1.5 right-2.5">{t.network.north}</span>
            <span
              className="absolute bottom-1 -translate-y-1/2 pl-1.5"
              style={{ left: `${((PAD + shown.scale.length) / shown.width) * 100}%` }}
            >
              {distance(shown.scale.metres)}
            </span>
          </div>
        )}
      </div>
      <figcaption className="text-callout text-text-2">{caption}</figcaption>
    </figure>
  );
}
