import { useState } from "react";
import type { Schema } from "./read";

type Model = Schema["FeederModel"];
type Line = Model["grid"]["lines"][number];
type Point = { x: number; y: number };

/** One drawing of the feeder: where a node is, how a line runs, the whole network. */
export type Drawing = {
  width: number;
  height: number;
  point: (node: string) => Point;
  segment: (line: Line) => string;
  drawing: string;
  dots: string;
  scale?: { x: number; y: number; length: number; label: string };
};

const WIDTH = 320;
const PAD = 12;
const METRES_PER_DEGREE = 111_320;

function nodeDots(points: Iterable<Point>) {
  return Array.from(points, ({ x, y }) => `M${x} ${y}h0.01`).join(" ");
}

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
  const height = Math.round(Math.min(240, Math.max(120, (WIDTH * spanY) / spanX)));
  const s = Math.min((WIDTH - 2 * PAD) / spanX, (height - 2 * PAD) / spanY);
  const offsetX = (WIDTH - s * spanX) / 2;
  const offsetY = (height - s * spanY) / 2;
  const project = ([lon, lat]: [number, number]): Point => ({
    x: +(offsetX + (lon * k - minX) * s).toFixed(2),
    y: +(offsetY + (-lat - minY) * s).toFixed(2),
  });
  const nodes = new Map<string, Point>();
  const root = locations[model.grid.transformer.id]?.[0];
  if (root) nodes.set(model.grid.transformer.node, project(root));
  for (const line of model.grid.lines) {
    const route = locations[line.id];
    if (route?.length) nodes.set(line.to, project(route[route.length - 1]));
  }
  const point = (node: string) => nodes.get(node) ?? { x: WIDTH / 2, y: height / 2 };
  const segment = (line: Line) =>
    (locations[line.id] ?? [])
      .map(project)
      .map((p, i) => `${i ? "L" : "M"}${p.x} ${p.y}`)
      .join("");
  const pxPerMetre = s / METRES_PER_DEGREE;
  const length = roundLength(WIDTH / 4 / pxPerMetre);
  return {
    width: WIDTH,
    height,
    point,
    segment,
    drawing: model.grid.lines.map(segment).join(" "),
    dots: nodeDots(nodes.values()),
    scale: {
      x: PAD,
      y: height - 6,
      length: +(length * pxPerMetre).toFixed(2),
      label: length >= 1000 ? `${length / 1000} km` : `${length} m`,
    },
  };
}

export function FeederFigure({
  schematic,
  map,
  route,
  current,
  root,
  label,
  caption,
}: {
  schematic: Drawing;
  map: Drawing | null;
  route: Line[];
  current: string;
  root: string;
  label: string;
  caption: string;
}) {
  const [geographic, setGeographic] = useState(true);
  const shown = map && geographic ? map : schematic;
  const marker = shown.point(current);
  const origin = shown.point(root);
  return (
    <figure className={`feeder-map${shown === map ? " geographic" : ""}`}>
      {map && (
        <fieldset className="figure-switch">
          <legend className="sr-only">Feeder drawing</legend>
          <button type="button" aria-pressed={geographic} onClick={() => setGeographic(true)}>
            Map
          </button>
          <button type="button" aria-pressed={!geographic} onClick={() => setGeographic(false)}>
            Schematic
          </button>
        </fieldset>
      )}
      <svg
        viewBox={`0 0 ${shown.width} ${shown.height}`}
        role="img"
        aria-label={`${shown === map ? "Map of the whole feeder, north up" : "Whole feeder"}. ${label}`}
      >
        <path d={shown.drawing} className="map-grid" />
        <path d={shown.dots} className="map-nodes" />
        <path d={route.map(shown.segment).join(" ")} className="map-route" />
        <rect x={origin.x - 3} y={origin.y - 3} width="6" height="6" />
        <circle cx={marker.x} cy={marker.y} r="4" />
        {shown.scale && (
          <g className="map-scale">
            <path d={`M${shown.scale.x} ${shown.scale.y - 3}v3h${shown.scale.length}v-3`} />
            <text x={shown.scale.x + shown.scale.length + 4} y={shown.scale.y}>
              {shown.scale.label}
            </text>
            <text x={shown.width - 8} y="14" textAnchor="end">
              N ↑
            </text>
          </g>
        )}
      </svg>
      <figcaption>{caption}</figcaption>
    </figure>
  );
}
