// Every component in every state, for the people who build the desk. Vite serves it at
// /dev/gallery; it is not part of the build and reads nothing from a service.
import { type ReactNode, useState } from "react";
import { createRoot } from "react-dom/client";
import missing from "../../../services/fmsd/fixtures/plant-check/missing.json";
import response from "../../../services/fmsd/fixtures/plant-check/response.json";
import { Icon } from "./design/Icon";
import { kw } from "./format";
import { Network } from "./Network";
import { Link, setParams, useLocation } from "./navigation";
import { PlantCase } from "./PlantCase";
import type { Schema } from "./read";
import { Trends } from "./Trends";
import {
  Button,
  Copy,
  Disclosure,
  Empty,
  Facts,
  Failure,
  Figure,
  Loading,
  Notice,
  Onward,
  Outcome,
  Pages,
  Panel,
  Partial,
  ROW,
  SearchField,
  Segments,
  Status,
  Time,
  type Tone,
} from "./ui";
import { catalogue, languageOf, speak, t } from "./words";
import "./gallery.css";

const at = "2026-06-18T11:26:02Z";
const digest = "0".repeat(64);

const samples: Schema["TrendSample"][] = Array.from({ length: 24 }, (_, i) => {
  const time = new Date(Date.parse(at) + i * 120_000 + (i > 17 ? 600_000 : 0)).toISOString();
  return {
    row_id: `row-${i}`,
    at: time,
    arrived_at: time,
    value: i === 12 ? null : Math.round(180 * Math.sin(i / 3.5)) / 10,
    status: i === 12 ? "rejected" : "observed",
  };
});
const channel = { source: "station-meter", kind: "asset", target: "T1" } as const;
const context = { feeder: "Riverside", evidence_head: digest, input_sha256: null };
const answers: Record<string, unknown> = {
  "/api/v1/trends": { ...context, channels: [channel] },
  "/api/v1/trends/series": {
    ...context,
    channel,
    unit: "kW",
    total: samples.length,
    max_age_seconds: 300,
    samples,
  },
};
window.fetch = async (input) => {
  const body = answers[new URL(String(input), window.location.origin).pathname];
  return new Response(JSON.stringify(body ?? null), { status: body ? 200 : 404 });
};

const model: Schema["FeederModel"] = {
  asset_names: { T1: "Riverside station" },
  grid: {
    v_nom_kv: 0.4,
    transformer: { id: "T1", node: "bus", rating: 400 },
    lines: [
      { id: "L-quay", from: "bus", to: "quay", rating: 190, r_ohm: 0.1 },
      { id: "L-wharf", from: "bus", to: "wharf", rating: 190, r_ohm: 0.1 },
      { id: "L-pier", from: "quay", to: "pier", rating: 120, r_ohm: 0.1 },
    ],
  },
  premises_count: 3,
  device_count: 2,
  premises_by_node: { pier: 2, wharf: 1 },
  configuration: {
    rule_set: "synthetic",
    topology_revision: "1",
    assignments_revision: "1",
    trigger: 0.9,
    max_data_age_seconds: 300,
    command_seconds: 3600,
    ack_seconds: 60,
    max_attempts: 3,
    max_switch_share: 0.5,
  },
};

function review(evidence: typeof response | typeof missing, partial: boolean) {
  return {
    input_sha256: digest,
    response: partial ? "incomplete" : "measured_response",
    retrieval_status: partial ? "unavailable" : "retrieved",
    findings: ["A finding the service wrote."],
    baseline_id: "meter-2",
    assessment_ids: ["meter-4", "meter-5"],
    evidence,
  } as unknown as Schema["PlantCheckReview"];
}

const Block = ({ name, children }: { name: string; children: ReactNode }) => (
  <section className="grid gap-3 border-t border-separator pt-4" aria-label={name}>
    <h2 className="text-title2 font-semibold">{name}</h2>
    {children}
  </section>
);
const Row = ({ children }: { children: ReactNode }) => (
  <div className="flex flex-wrap items-center gap-3">{children}</div>
);

const tones: Tone[] = ["critical", "soon", "done", "info"];

function Gallery() {
  const url = useLocation();
  speak(languageOf(url));
  const [segment, setSegment] = useState<"map" | "schematic">("map");
  return (
    <main className="mx-auto grid max-w-5xl gap-6 px-4 py-6">
      <header className="flex flex-wrap items-center justify-between gap-4">
        <h1 className="text-title1 font-semibold">Component gallery</h1>
        <Row>
          <Button onClick={() => setParams({ lang: "de" })}>Deutsch</Button>
          <Button onClick={() => setParams({ lang: "en" })}>English</Button>
          {(["light", "dark"] as const).map((theme) => (
            <Button key={theme} onClick={() => document.documentElement.setAttribute("data-theme", theme)}>
              {theme}
            </Button>
          ))}
        </Row>
      </header>
      <Block name="Status">
        <Row>
          {tones.map((tone) => (
            <Status key={tone} tone={tone}>
              {tone}
            </Status>
          ))}
          <Status>no tone</Status>
        </Row>
        <Row>
          {Object.keys(catalogue.de.outcomes).map((outcome) => (
            <Outcome key={outcome} outcome={outcome} />
          ))}
          <Outcome outcome="A word this desk does not know" />
        </Row>
        {tones.map((tone) => (
          <Notice key={tone} tone={tone} title={tone}>
            The next step stands here.
          </Notice>
        ))}
      </Block>
      <Block name="Controls">
        <Row>
          <Button strong icon="renew">
            Strong
          </Button>
          <Button>Quiet</Button>
          <Button strong disabled>
            Strong, disabled
          </Button>
          <Button disabled>Quiet, disabled</Button>
          <Copy text={() => "copied"} done="Copied.">
            Copy
          </Copy>
          <Segments
            label="Drawing"
            value={segment}
            options={[
              ["map", "Map"],
              ["schematic", "Schematic"],
            ]}
            onChoose={setSegment}
          />
          <Link href="/dev/gallery">Link</Link>
          <Onward href="/dev/gallery">Onward</Onward>
          <Onward back href="/dev/gallery">
            Back
          </Onward>
        </Row>
        <SearchField id="gallery-search" label="Search" placeholder="Name or ID" className="max-w-sm" />
        <Disclosure summary="Folded" open>
          <p>What was folded.</p>
        </Disclosure>
        <ul className="border-t border-separator">
          {["Current row", "Another row"].map((name, i) => (
            <li key={name}>
              <Link href="/dev/gallery" className={ROW} aria-current={i ? undefined : "true"}>
                {name}
              </Link>
            </li>
          ))}
        </ul>
        <Pages label="Pages" previous="/dev/gallery" next="/dev/gallery" />
      </Block>
      <Block name="Values">
        <Panel>
          <dl className="mb-4 flex gap-12">
            <Figure label="Requested limit">{kw(4.2)}</Figure>
            <Figure label="Charging setpoint">{kw(-80)}</Figure>
          </dl>
          <Facts
            rows={[
              ["Threshold", <span key="threshold">{kw(1023.4)}</span>],
              ["Valid until", <Time key="until" at={at} />],
              ["No time", <Time key="none" at={null} />],
            ]}
          />
        </Panel>
      </Block>
      <Block name="View states">
        <Empty title="Empty">
          <p>What will appear, and the step that makes it appear.</p>
        </Empty>
        <Loading />
        <Failure what="It failed." problem={{ status: 503 }} onRetry={() => {}} />
        <Failure what="No answer." problem={{}} />
        <Partial>Showing the latest 25 of 40.</Partial>
      </Block>
      <Block name="Icons">
        <Row>
          {(["back", "chevron", "copy", "search", "menu", "person", "external"] as const).map((name) => (
            <Icon key={name} name={name} />
          ))}
        </Row>
      </Block>
      <Block name="Feeder drawing">
        <Network model={model} params={url.searchParams} />
      </Block>
      <Block name="Trend">
        <Trends url={url} feeder="Riverside" head={digest} digest={null} />
      </Block>
      <Block name="Plant case, measured">
        <PlantCase review={review(response, false)} demos={[]} record={0} context={url} />
      </Block>
      <Block name="Plant case, missing readings">
        <PlantCase review={review(missing, true)} demos={[]} record={0} context={url} />
      </Block>
      <p className="text-callout text-text-2">{t.brand.desk}</p>
    </main>
  );
}

const root = document.getElementById("root");
if (root) createRoot(root).render(<Gallery />);
