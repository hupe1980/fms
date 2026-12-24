// A local rehearsal file: read in this tab, checked field by field, never sent anywhere. The
// outcome compares the recorded meter with the recorded cap; a receipt alone earns nothing.
import { useRef, useState } from "react";
import { kw } from "./format";
import { feederAreas, Shell, useSource } from "./Shell";
import { Disclosure, Facts, Failure, Head, Panel, Status, Time } from "./ui";
import { t } from "./words";

type Refusal = keyof typeof t.profile.errors;
class Refused extends Error {
  constructor(readonly why: Refusal) {
    super(why);
  }
}

const maxFileBytes = 64 * 1024;
type Reading = { at: string; target_kw: number; comparison_kw: number };
type Recording = {
  schema: string;
  program_id: string;
  event_id: string;
  report_id: string;
  message_id: string;
  transformer: string;
  target: string;
  comparison_target: string;
  start: string;
  end: string;
  cap_kw: number;
  peer_status: string;
  publisher_version: string;
  peer_version: string;
  peer_decoder: string;
  event_name: string;
  lifted: boolean;
  samples: [Reading, Reading, Reading];
};

function objectId(value: unknown): value is string {
  return typeof value === "string" && /^[A-Za-z0-9_-]{1,128}$/.test(value);
}

function release(crate: "openadr" | "flexibility", value: unknown): value is string {
  return (
    typeof value === "string" &&
    value.length <= 64 &&
    new RegExp(`^${crate} (?:0|[1-9]\\d*)\\.(?:0|[1-9]\\d*)\\.(?:0|[1-9]\\d*)$`).test(value)
  );
}

function label(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0 && value.length <= 128;
}

function second(value: unknown): value is string {
  if (typeof value !== "string" || !/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/.test(value)) return false;
  const ms = Date.parse(value);
  return Number.isFinite(ms) && new Date(ms).toISOString().replace(".000Z", "Z") === value;
}

function power(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value) && value >= 0;
}

function object(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function reading(value: unknown): value is Reading {
  return (
    object(value) &&
    Object.keys(value).length === 3 &&
    second(value.at) &&
    power(value.target_kw) &&
    power(value.comparison_kw)
  );
}

function parseRecording(value: unknown): Recording {
  if (!object(value) || value.schema !== "fms.openadr-site-cap.v1") throw new Refused("schema");
  if (
    Object.keys(value).length !== 18 ||
    !release("openadr", value.publisher_version) ||
    !release("openadr", value.peer_version) ||
    !release("flexibility", value.peer_decoder) ||
    !objectId(value.program_id) ||
    !objectId(value.event_id) ||
    !objectId(value.report_id) ||
    !label(value.transformer) ||
    !label(value.target) ||
    !label(value.comparison_target) ||
    value.target === value.comparison_target ||
    !label(value.event_name) ||
    typeof value.lifted !== "boolean" ||
    typeof value.message_id !== "string" ||
    !/^[1-9][0-9]{0,19}$/.test(value.message_id) ||
    BigInt(value.message_id) > 18446744073709551615n ||
    value.peer_status !== "EVENT_RECEIVED"
  )
    throw new Refused("identity");
  if (
    !second(value.start) ||
    !second(value.end) ||
    value.start >= value.end ||
    !power(value.cap_kw) ||
    value.cap_kw === 0
  )
    throw new Refused("window");
  const samples = value.samples;
  if (
    !Array.isArray(samples) ||
    samples.length !== 3 ||
    !samples.every(reading) ||
    samples[0].at >= value.start ||
    samples[1].at !== value.start ||
    samples[2].at !== value.end
  )
    throw new Refused("samples");
  return {
    schema: value.schema,
    publisher_version: value.publisher_version,
    peer_version: value.peer_version,
    peer_decoder: value.peer_decoder,
    program_id: value.program_id,
    event_id: value.event_id,
    report_id: value.report_id,
    message_id: value.message_id,
    transformer: value.transformer,
    target: value.target,
    comparison_target: value.comparison_target,
    start: value.start,
    end: value.end,
    cap_kw: value.cap_kw,
    peer_status: value.peer_status,
    event_name: value.event_name,
    lifted: value.lifted,
    samples: [samples[0], samples[1], samples[2]],
  };
}

function Review({ run }: { run: Recording }) {
  const [before, active, expiry] = run.samples;
  const withinCap = active.target_kw <= run.cap_kw;
  const words = t.profile;
  return (
    <section aria-label={words.review} className="grid gap-4">
      <Panel>
        <p className="text-callout text-text-2">
          {run.transformer} · {run.target}
        </p>
        <h2 className="my-1">
          <Status tone={withinCap ? "done" : "critical"}>{withinCap ? words.within : words.missed}</Status>
        </h2>
        <p className="mb-4 text-title3">{words.drew(kw(active.target_kw), kw(run.cap_kw))}</p>
        <Facts
          rows={[
            [words.receipt, words.received],
            [words.lift, run.lifted ? words.withdrawn : words.notLifted],
            [words.comparison, run.comparison_target],
          ]}
        />
      </Panel>
      <Panel>
        <Head title={words.timeline} />
        <ol className="timeline">
          {run.samples.map((sample, i) => (
            <li key={sample.at}>
              <div className="flex flex-wrap justify-between gap-x-4">
                <strong className="font-semibold">{words.phases[i]}</strong>
                <span className="text-callout text-text-2">
                  <Time at={sample.at} />
                </span>
              </div>
              <p>
                {run.target} · {kw(sample.target_kw)}{" "}
                <span className="block text-text-2 sm:ml-4 sm:inline">
                  {run.comparison_target} · {kw(sample.comparison_kw)}
                </span>
              </p>
              {i > 0 && (
                <p className="text-callout text-text-2">
                  {i === 1
                    ? words.ceiling(kw(run.cap_kw))
                    : expiry.target_kw === before.target_kw
                      ? words.matches
                      : words.differs}
                </p>
              )}
            </li>
          ))}
        </ol>
        <p>
          {run.samples.every((s) => s.comparison_kw === before.comparison_kw)
            ? words.steady(run.comparison_target, kw(before.comparison_kw))
            : words.changed(run.comparison_target)}
        </p>
      </Panel>
      <Panel>
        <Disclosure summary={words.trace}>
          <Facts
            rows={[
              [words.ids.message, run.message_id],
              [words.ids.program, run.program_id],
              [words.ids.event, run.event_id],
              [words.ids.name, run.event_name],
              [words.ids.report, run.report_id],
              [words.ids.status, run.peer_status],
              [words.ids.publisher, run.publisher_version],
              [words.ids.peer, run.peer_version],
              [words.ids.decoder, run.peer_decoder],
            ]}
          />
        </Disclosure>
      </Panel>
    </section>
  );
}

export function ControlProfile() {
  const source = useSource(true);
  const [recording, setRecording] = useState<Recording>();
  const [refusal, setRefusal] = useState<Refusal>();
  const latest = useRef(0);
  async function open(file: File | undefined) {
    const selection = ++latest.current;
    setRecording(undefined);
    setRefusal(undefined);
    if (!file) return;
    try {
      if (file.size > maxFileBytes) throw new Refused("size");
      const recording = parseRecording(JSON.parse(await file.text()));
      if (selection === latest.current) setRecording(recording);
    } catch (error) {
      if (selection === latest.current)
        setRefusal(
          error instanceof SyntaxError ? "json" : error instanceof Refused ? error.why : "unreadable",
        );
    }
  }
  return (
    <Shell
      area="profile"
      areas={feederAreas(source, "profile")}
      title={t.areas.profile}
      band={
        <>
          <span className="font-semibold text-text">{t.profile.mode}</span>
          <span>{t.profile.intro}</span>
        </>
      }
    >
      <div className="grid max-w-4xl gap-4 px-4 py-4 md:px-(--page-gutter)">
        <Panel className="no-print">
          <label htmlFor="recording" className="mb-1 block text-headline">
            {t.profile.open}
          </label>
          <input
            className="block w-full max-w-md min-w-0 rounded-control border border-separator p-1 file:mr-2 file:min-h-7 file:cursor-pointer file:rounded-[8px] file:border-0 file:bg-fill-strong file:px-3 file:font-semibold file:text-text"
            id="recording"
            type="file"
            accept=".json,application/json"
            aria-describedby="recording-help"
            onChange={(e) => void open(e.target.files?.[0])}
          />
          <p id="recording-help" className="mt-1 text-callout text-text-2">
            {t.profile.help}
          </p>
        </Panel>
        {refusal && <Failure what={t.profile.errors[refusal]} />}
        <p className="sr-only" role="status">
          {recording ? t.profile.loaded : ""}
        </p>
        {recording && <Review key={recording.event_id} run={recording} />}
      </div>
    </Shell>
  );
}
