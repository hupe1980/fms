import { useRef, useState } from "react";
import { DeskHeader } from "./DeskHeader";
import { Link } from "./navigation";
import { time } from "./read";
import { useDeskTitle } from "./replay-navigation";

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
  if (!object(value) || value.schema !== "fms.openadr-site-cap.v1")
    throw Error("Choose an FMS OpenADR site-cap recording in JSON format.");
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
    throw Error("The recording contains an invalid identity, protocol version or peer receipt.");
  if (
    !second(value.start) ||
    !second(value.end) ||
    value.start >= value.end ||
    !power(value.cap_kw) ||
    value.cap_kw === 0
  )
    throw Error("The recording needs a positive import cap and an ordered UTC control window.");
  const samples = value.samples;
  if (
    !Array.isArray(samples) ||
    samples.length !== 3 ||
    !samples.every(reading) ||
    samples[0].at >= value.start ||
    samples[1].at !== value.start ||
    samples[2].at !== value.end
  )
    throw Error("Expected paired meter readings before the cap, at its start and at expiry.");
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

const kw = (value: number) => `${value} kW`;
function Review({ run }: { run: Recording }) {
  const [before, active, expiry] = run.samples;
  const withinCap = active.target_kw <= run.cap_kw;
  const response = withinCap ? "Within cap" : "Missed response";
  return (
    <section className="profile-review" aria-label="Control profile evidence">
      <div className="profile-outcome">
        <div>
          <p className="eyebrow">
            {run.transformer} · {run.target}
          </p>
          <h2>{response}</h2>
          <p>
            At the start of the window, the site drew <strong>{kw(active.target_kw)}</strong> against a{" "}
            <strong>{kw(run.cap_kw)}</strong> import cap.
          </p>
        </div>
        <dl>
          <dt>Peer receipt</dt>
          <dd>Event received</dd>
          <dt>Lift</dt>
          <dd>{run.lifted ? "Withdrawn; the VEN no longer lists it" : "Not lifted"}</dd>
          <dt>Comparison site</dt>
          <dd>{run.comparison_target}</dd>
        </dl>
      </div>
      <h3>Control timeline</h3>
      <ol className="timeline profile-timeline">
        {run.samples.map((sample, i) => (
          <li key={sample.at}>
            <div>
              <strong>{["Before the cap", "Cap in effect", "Cap expired"][i]}</strong>
              <time dateTime={sample.at}>{time(sample.at)}</time>
            </div>
            <p>
              {run.target} · {kw(sample.target_kw)} <span> / </span> {run.comparison_target} ·{" "}
              {kw(sample.comparison_kw)}
            </p>
            {i === 1 && <small>Requested ceiling · {kw(run.cap_kw)}</small>}
            {i === 2 && (
              <small>
                {expiry.target_kw === before.target_kw
                  ? "Target draw matches its baseline."
                  : "Target draw differs from its baseline."}
              </small>
            )}
          </li>
        ))}
      </ol>
      <p>
        {run.samples.every((s) => s.comparison_kw === before.comparison_kw)
          ? `${run.comparison_target} stayed at ${kw(before.comparison_kw)} across all three readings.`
          : `${run.comparison_target} also changed during this rehearsal.`}
      </p>
      <details className="profile-trace">
        <summary>Protocol identifiers and versions</summary>
        <dl>
          {[
            ["Engine message", run.message_id],
            ["Program", run.program_id],
            ["Event", run.event_id],
            ["Event name", run.event_name],
            ["Report", run.report_id],
            ["Reported status", run.peer_status],
            ["Publisher", run.publisher_version],
            ["Receiver", run.peer_version],
            ["Receiver cap decoder", run.peer_decoder],
          ].map(([label, value]) => (
            <div key={label}>
              <dt>{label}</dt>
              <dd>{value}</dd>
            </div>
          ))}
        </dl>
      </details>
    </section>
  );
}

export function ControlProfile() {
  useDeskTitle("OpenADR rehearsal");
  const [recording, setRecording] = useState<Recording>();
  const [error, setError] = useState("");
  const latest = useRef(0);
  async function open(file: File | undefined) {
    const selection = ++latest.current;
    setRecording(undefined);
    setError("");
    if (!file) return;
    try {
      if (file.size > maxFileBytes) throw Error("Choose a recording of 64 KiB or less.");
      const recording = parseRecording(JSON.parse(await file.text()));
      if (selection === latest.current) setRecording(recording);
    } catch (error) {
      if (selection === latest.current)
        setError(
          error instanceof SyntaxError
            ? "This file contains invalid JSON."
            : error instanceof Error
              ? error.message
              : "Could not read the file.",
        );
    }
  }
  return (
    <>
      <a className="skip" href="#workspace">
        Skip to OpenADR rehearsal
      </a>
      <DeskHeader mode="Local rehearsal" />
      <main id="workspace" tabIndex={-1} className="profile-page">
        <Link href="/">← Network overview</Link>
        <div className="overview">
          <div>
            <p className="eyebrow">OpenADR · synthetic site meters</p>
            <h1>OpenADR rehearsal</h1>
            <p>Review a time-limited site import cap and the response at two meters.</p>
          </div>
        </div>
        <div className="my-6 grid min-w-0 grid-cols-1 justify-items-start gap-1 print:hidden">
          <label htmlFor="recording">Open a rehearsal recording</label>
          <input
            className="block w-full max-w-md min-w-0 rounded-lg border border-solid border-line bg-white p-1 text-sm file:mr-2 file:cursor-pointer file:rounded-md file:border-0 file:bg-wash file:px-3 file:py-2 file:font-semibold file:text-accent"
            id="recording"
            type="file"
            accept=".json,application/json"
            aria-describedby="recording-help"
            onChange={(e) => void open(e.target.files?.[0])}
          />
          <small className="mt-1" id="recording-help">
            Choose the JSON written by <code>fms-lab openadr-site-cap</code>. The file stays in this browser
            tab.
          </small>
        </div>
        {error && <p role="alert">{error}</p>}
        <p className="sr-only" role="status">
          {recording ? "Recording loaded." : ""}
        </p>
        {recording && <Review key={recording.event_id} run={recording} />}
      </main>
    </>
  );
}
