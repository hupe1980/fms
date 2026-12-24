// One reading, one proposal and the snapshot that holds them, as the live service reports them.
import type { components } from "../src/schema";

export type Snapshot = components["schemas"]["TelemetrySnapshot"];
export const at = "2026-11-24T18:02:05Z";
export const next = "2026-11-24T18:07:06Z";
export const point: Snapshot["points"][number] = {
  kind: "asset",
  target: "T1",
  ca: 1,
  ioa: 100,
  value: 25,
  unit: "kW",
  quality: "good",
  freshness: "fresh",
  measured_at: "2026-11-24T18:02:03Z",
  arrived_at: at,
};
export const proposal: Snapshot["proposals"][number] = {
  at,
  asset: "T1",
  target: "ems-1",
  limit_kw: 7.56,
  evidence_seq: 7,
  cause: "relieve",
  floor_kw: 4.2,
  valid_until: "2026-11-24T18:32:05Z",
  constraint: {
    kind: "thermal",
    voltage_node: null,
    estimate: 25.2,
    threshold: 22,
    unit: "kW",
    quality: "reconciled",
  },
  input_count: 1,
  inputs: [
    {
      source: "station-rtu",
      kind: "asset",
      target: "T1",
      measured_at: "2026-11-24T18:02:03Z",
      value: 25,
      unit: "kW",
      arrived_at: at,
      ca: 1,
      ioa: 100,
    },
  ],
};
export const initial: Snapshot = {
  feeder: "North",
  source: "station-rtu",
  topology_revision: "north-v1",
  connection: "connected",
  transport: "IEC 62351-3 · TLSv1_3 · TLS13_AES_256_GCM_SHA384 · CN=station",
  capture: "recording",
  updated_at: at,
  last_tick_at: at,
  diagnostic: null,
  ignored: 0,
  points: [point],
  proposal_count: 1,
  proposals: [proposal],
  alarms: [],
  head: "f".repeat(64),
  msb: null,
  cluster: null,
};
