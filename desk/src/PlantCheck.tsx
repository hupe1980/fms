import { useState } from "react";
import { DeskHeader } from "./DeskHeader";
import { Link } from "./navigation";
import { AttemptHistory, dispatchTime, outcomes, purposes } from "./PlantAttempts";
import { caseAddress, fleetAddress, PlantDirectory } from "./PlantDirectory";
import { type Schema, useRead } from "./read";
import { useDeskTitle } from "./replay-navigation";

type Review = Schema["PlantCheckReview"];
type Entry = {
  id: string;
  at: string;
  label: string;
  lane: "meter" | "control" | "retrieval";
  detail: string;
  kw?: number | null;
};

const signed = (kw: number) => String(kw).replace("-", "−");
const power = (kw: number) => `${signed(kw)} kW`;
const hour = (at: number) => new Date(at).toISOString().slice(11, 19);
const stamp = (at: string) => <time dateTime={at}>{at}</time>;

function records(review: Review): Entry[] {
  const { plant, readings, instruction, retrieval } = review.evidence;
  const events: Entry[] = readings.map((r) => {
    const commissioned =
      plant.boundary_kind === "individual_plant" &&
      r.source === plant.meter_source &&
      r.boundary === plant.boundary;
    const label =
      r.id === review.baseline_id
        ? "Baseline reading"
        : review.assessment_ids.includes(r.id)
          ? "Assessment reading"
          : "Context reading";
    return {
      id: r.id,
      at: r.at,
      lane: "meter",
      label,
      kw: commissioned ? r.injection_kw : undefined,
      detail: `${r.injection_kw === null ? "Unavailable" : power(r.injection_kw)} · ${r.source} · ${r.boundary}`,
    };
  });
  events.push({
    id: instruction.id,
    at: instruction.dispatched_at,
    lane: "control",
    label: "Instruction sent",
    detail: `Requested feed-in ${power(instruction.target_kw)} · ${instruction.plant_id} · ${instruction.control_path}`,
  });
  if (instruction.acknowledged_at && instruction.acknowledgement_id)
    events.push({
      id: instruction.acknowledgement_id,
      at: instruction.acknowledged_at,
      lane: "control",
      label: "Receipt acknowledged",
      detail: instruction.control_path,
    });
  events.push({
    id: retrieval.id,
    at: retrieval.requested_at,
    lane: "retrieval",
    label: "Feed-in requested",
    detail: "Request for actual feed-in",
  });
  if (retrieval.reply)
    events.push({
      id: retrieval.reply.id,
      at: retrieval.reply.at,
      lane: "retrieval",
      label: "Retrieval reply",
      detail: `References meter record ${retrieval.reply.reading_id}`,
    });
  return events.sort((a, b) => Date.parse(a.at) - Date.parse(b.at));
}

function Trace({ review }: { review: Review }) {
  const { plant, instruction } = review.evidence;
  const events = records(review);
  const [selected, select] = useState(() =>
    Math.max(
      0,
      events.findIndex((r) => r.id === review.assessment_ids[0]),
    ),
  );
  const record = events[selected];
  const start = Math.min(Date.parse(instruction.baseline_from), ...events.map((r) => Date.parse(r.at)));
  const end = Math.max(Date.parse(instruction.ends_at), ...events.map((r) => Date.parse(r.at)));
  const position = (at: string) => 3 + (94 * (Date.parse(at) - start)) / (end - start);
  const values = events.flatMap((r) => (typeof r.kw === "number" ? [r.kw] : []));
  const high = Math.max(0, instruction.target_kw + instruction.tolerance_kw, ...values);
  const low = Math.min(0, instruction.target_kw - instruction.tolerance_kw, ...values);
  const height = (kw: number) => 86 - (72 * (kw - low)) / (high - low || 1);
  const baseline = events.find((r) => r.id === review.baseline_id);
  const assessment = events.flatMap((r) =>
    review.assessment_ids.includes(r.id) && typeof r.kw === "number" ? [r.kw] : [],
  );
  const minimum = Math.min(...assessment);
  const maximum = Math.max(...assessment);
  const from = position(instruction.assess_from);
  const to = position(instruction.ends_at);
  const send = position(instruction.dispatched_at);
  const chooseMark = (event: React.PointerEvent<SVGSVGElement>) => {
    if (!(event.target instanceof SVGElement)) return;
    const index = event.target.getAttribute("data-record");
    if (index !== null) select(Number(index));
  };
  const markerY = (r: Entry) => (r.lane === "control" ? 23 : r.lane === "retrieval" ? 75 : null);
  return (
    <section className="plant-trace" aria-labelledby="plant-trace-heading">
      <h2 id="plant-trace-heading">Plant response</h2>
      <p>
        {plant.boundary} · {plant.meter_source}
      </p>
      <div className="plant-power">
        <div>
          <span>Before dispatch</span>
          <strong>{typeof baseline?.kw === "number" ? power(baseline.kw) : "Unavailable"}</strong>
        </div>
        <div>
          <span>In assessment window</span>
          <strong>
            {!assessment.length
              ? "Unavailable"
              : minimum === maximum
                ? power(minimum)
                : `${signed(minimum)} to ${power(maximum)}`}
          </strong>
        </div>
      </div>
      <figure aria-label="Plant meter and control records on one UTC time axis">
        <div className="plant-y-title">Active power (kW) · feed-in + / import −</div>
        <div className="plant-plot" aria-hidden="true">
          <div className="plant-values">
            {[...new Set([high, low])].map((v) => (
              <span key={v} style={{ top: `${height(v)}%` }}>
                {v}
              </span>
            ))}
          </div>
          <svg onPointerDown={chooseMark} role="img" aria-label="Recorded plant power">
            <title>Recorded plant power and requested setpoint</title>
            <rect className="plant-window" x={`${from}%`} y="5%" width={`${to - from}%`} height="90%" />
            <line className="trend-zero" x1="0%" x2="100%" y1={`${height(0)}%`} y2={`${height(0)}%`} />
            <line
              className="plant-request-line"
              x1={`${send}%`}
              x2={`${to}%`}
              y1={`${height(instruction.target_kw)}%`}
              y2={`${height(instruction.target_kw)}%`}
            />
            <line
              className="plant-cursor"
              x1={`${position(record.at)}%`}
              x2={`${position(record.at)}%`}
              y1="0%"
              y2="100%"
            />
            {events.map((r, i) =>
              r.kw === undefined ? null : r.kw === null ? (
                <line
                  key={r.id}
                  data-record={i}
                  className="trend-gap"
                  x1={`${position(r.at)}%`}
                  x2={`${position(r.at)}%`}
                  y1="5%"
                  y2="95%"
                />
              ) : (
                <circle
                  key={r.id}
                  data-record={i}
                  className={selected === i ? "plant-selected" : "trend-dot"}
                  cx={`${position(r.at)}%`}
                  cy={`${height(r.kw)}%`}
                  r={selected === i ? 6 : 4}
                />
              ),
            )}
          </svg>
        </div>
        <div className="plant-lanes" aria-hidden="true">
          <div>
            <span>Control</span>
            <span>Retrieval</span>
          </div>
          <svg onPointerDown={chooseMark} role="img" aria-label="Dispatch and retrieval records">
            <title>Control and retrieval records on the measurement time axis</title>
            {[23, 75].map((y) => (
              <line key={y} className="trend-grid" x1="0" x2="100%" y1={`${y}%`} y2={`${y}%`} />
            ))}
            <line
              className="plant-cursor"
              x1={`${position(record.at)}%`}
              x2={`${position(record.at)}%`}
              y1="0"
              y2="100%"
            />
            {events.map((r, i) => {
              const y = markerY(r);
              return y === null ? null : (
                <circle
                  key={r.label}
                  data-record={i}
                  className={selected === i ? "plant-selected" : "plant-event"}
                  cx={`${position(r.at)}%`}
                  cy={`${y}%`}
                  r="4"
                />
              );
            })}
          </svg>
        </div>
        <div className="plant-time-scale">
          <span>{hour(start)}</span>
          <span>{hour(end)} UTC</span>
        </div>
        <figcaption className="plant-legend">
          <span>
            <i className="trend-legend-dot" />
            Meter reading
          </span>
          <span>
            <i className="plant-rule" />
            Requested feed-in
          </span>
          <span>
            <i className="plant-shade" />
            Assessment window
          </span>
          {events.some((r) => r.kw === null) && (
            <span>
              <i className="trend-legend-gap" />
              Unavailable
            </span>
          )}
        </figcaption>
      </figure>
      <div className="plant-inspect">
        <div className="plant-picker">
          <label htmlFor="plant-record">Inspect timeline record</label>
          <div>
            <button
              type="button"
              aria-label="Previous record"
              disabled={selected === 0}
              onClick={() => select(selected - 1)}
            >
              ←
            </button>
            <select
              id="plant-record"
              value={selected}
              onChange={(e) => select(Number(e.currentTarget.value))}
            >
              {events.map((r, i) => (
                <option key={`${r.id}-${r.label}`} value={i}>
                  {hour(Date.parse(r.at))} · {r.label}
                </option>
              ))}
            </select>
            <button
              type="button"
              aria-label="Next record"
              disabled={selected === events.length - 1}
              onClick={() => select(selected + 1)}
            >
              →
            </button>
          </div>
        </div>
        <div aria-live="polite">
          <strong>{record.detail}</strong>
          <small>
            {record.id} · {stamp(record.at)}
          </small>
        </div>
      </div>
      <details className="plant-records">
        <summary>All timeline records ({events.length})</summary>
        <ol>
          {events.map((r) => (
            <li key={`${r.id}-${r.label}`}>
              <div>
                <strong>{r.label}</strong>
                {stamp(r.at)}
              </div>
              <div>
                {r.detail}
                <small>{r.id}</small>
              </div>
            </li>
          ))}
        </ol>
      </details>
    </section>
  );
}

const demos = [
  ["response", "Measured response"],
  ["no-response", "No response"],
  ["missing", "Missing readings"],
] as const;

function Case({
  review,
  demo,
  available,
  attemptCount,
  context,
}: {
  review: Review;
  demo?: string;
  available: readonly string[];
  attemptCount?: number;
  context: URL;
}) {
  const { plant, instruction, retrieval, determination, profile, id, readings } = review.evidence;
  const returned = readings.find((r) => r.id === retrieval.reply?.reading_id);
  const charging = plant.kind === "storage" && instruction.target_kw < 0;
  const [copied, setCopied] = useState("");
  async function copyLink() {
    const url = new URL(
      caseAddress(plant.id, { demo, attempt: demo ? undefined : id, digest: review.input_sha256 }),
      window.location.origin,
    );
    try {
      await navigator.clipboard.writeText(url.href);
      setCopied("Case link copied.");
    } catch {
      setCopied(url.href);
    }
  }
  return (
    <>
      <div className="plant-mast">
        <div>
          <p className="eyebrow">Steuerbarkeitscheck · {purposes[review.evidence.purpose]}</p>
          <h1>{plant.name}</h1>
          <p>
            {plant.kind === "generation" ? "Generating plant" : "Storage plant"} · {plant.id} ·{" "}
            <time dateTime={instruction.dispatched_at}>
              {dispatchTime.format(new Date(instruction.dispatched_at))} UTC
            </time>
          </p>
          {!demo && (
            <p className="plant-attempt-caption">
              Attempt {id}
              {review.evidence.work_order && <> · Work order {review.evidence.work_order}</>}
            </p>
          )}
        </div>
        <div>
          {attemptCount && attemptCount > 1 ? (
            <Link
              className="plant-history-link"
              href={caseAddress(plant.id, { history: true, context })}
              state={{ attemptReturn: id }}
            >
              All attempts ({attemptCount})
            </Link>
          ) : null}
          <button type="button" onClick={() => void copyLink()}>
            Copy case link
          </button>
          <small role="status">{copied}</small>
        </div>
      </div>
      {available.length > 1 && (
        <nav aria-label="Compare demo cases" className="plant-demos">
          <span>Compare demo cases</span>
          {demos
            .filter(([slug]) => available.includes(slug))
            .map(([slug, label]) => (
              <a
                key={slug}
                href={caseAddress(plant.id, { demo: slug, context })}
                aria-current={slug === demo ? "page" : undefined}
              >
                {label}
              </a>
            ))}
        </nav>
      )}
      <div className="plant-summary">
        <div className={`plant-result ${review.response}`}>
          <span>Physical response</span>
          <strong>{outcomes[review.response]}</strong>
        </div>
        <div>
          <span>{charging ? "Charging setpoint" : "Requested feed-in"}</span>
          <strong>{power(instruction.target_kw)}</strong>
          <small>±{power(instruction.tolerance_kw)} · case tolerance</small>
        </div>
        <div>
          <span>Actual feed-in retrieval</span>
          <strong>{review.retrieval_status === "retrieved" ? "Retrieved" : "Unavailable"}</strong>
        </div>
      </div>
      <div className="plant-columns">
        <Trace review={review} />
        <aside aria-label="Review evidence" className="plant-evidence">
          <section aria-labelledby="plant-basis">
            <h2 id="plant-basis">Evidence assessment</h2>
            <ul>
              {review.findings.map((f) => (
                <li key={f}>{f}</li>
              ))}
            </ul>
          </section>
          <section aria-labelledby="plant-determination">
            <h2 id="plant-determination">Operator determination</h2>
            {determination ? (
              <>
                <strong>{outcomes[determination.outcome]}</strong>
                <p>{determination.reason}</p>
                <small>
                  {determination.reviewer} · {stamp(determination.at)}
                </small>
              </>
            ) : (
              <p>No operator determination recorded.</p>
            )}
          </section>
          <section aria-labelledby="plant-retrieval">
            <h2 id="plant-retrieval">Actual feed-in retrieval</h2>
            <p>
              {review.retrieval_status === "retrieved" && returned && returned.injection_kw !== null ? (
                <strong>{power(returned.injection_kw)}</strong>
              ) : (
                "No retrieved meter value"
              )}
            </p>
            <dl>
              <div>
                <dt>Request</dt>
                <dd>
                  {retrieval.id}
                  <small>{stamp(retrieval.requested_at)}</small>
                </dd>
              </div>
              <div>
                <dt>Reply</dt>
                <dd>
                  {retrieval.reply ? (
                    <>
                      {retrieval.reply.id}
                      <small>
                        {stamp(retrieval.reply.at)} · {retrieval.reply.reading_id}
                      </small>
                    </>
                  ) : (
                    "No reply recorded"
                  )}
                </dd>
              </div>
            </dl>
          </section>
        </aside>
      </div>
      <details className="plant-scope">
        <summary>Case scope and source</summary>
        <dl>
          {[
            ["Case", id],
            ["Purpose", purposes[review.evidence.purpose]],
            ["Profile", profile],
            ["Origin", "Synthetic"],
            ["Control path", plant.control_path],
            ["Instructed plant", instruction.plant_id],
            ["Instruction path", instruction.control_path],
            ["Meter source", plant.meter_source],
            ["Recorded boundary", plant.boundary],
            [
              "Boundary type",
              { individual_plant: "Individual plant", aggregate: "Aggregate", unknown: "Unknown" }[
                plant.boundary_kind
              ],
            ],
            ["Baseline opens", instruction.baseline_from],
            ["Assessment opens", instruction.assess_from],
            ["Instruction ends", instruction.ends_at],
            ["Input SHA-256", review.input_sha256],
          ].map(([label, value]) => (
            <div key={label}>
              <dt>{label}</dt>
              <dd>{value}</dd>
            </div>
          ))}
        </dl>
      </details>
    </>
  );
}

export function PlantCheck({ url }: { url: URL }) {
  const pins = url.searchParams.getAll("sha256");
  const selections = url.searchParams.getAll("demo");
  const selected = selections[0];
  const badDemo =
    selections.length > 1 || (selections.length === 1 && !demos.some(([slug]) => slug === selected));
  const plants = url.searchParams.getAll("plant");
  const requestedPlant = plants[0];
  const attempts = url.searchParams.getAll("attempt");
  const requestedAttempt = attempts[0];
  const historyFlags = url.searchParams.getAll("history");
  const historyRequested = historyFlags.length > 0;
  const invalid =
    badDemo ||
    attempts.length > 1 ||
    (attempts.length === 1 && (!requestedPlant || !requestedAttempt.trim() || selections.length > 0)) ||
    (historyRequested &&
      (historyFlags.length !== 1 ||
        historyFlags[0] !== "1" ||
        !requestedPlant ||
        pins.length > 0 ||
        selections.length > 0 ||
        attempts.length > 0)) ||
    plants.length > 1 ||
    (plants.length === 1 && !requestedPlant.trim()) ||
    pins.length > 1 ||
    (pins.length === 1 &&
      (!requestedPlant || (!requestedAttempt && !selected) || !/^[a-f0-9]{64}$/.test(pins[0])));
  const params = new URLSearchParams();
  if (requestedPlant) params.set("plant", requestedPlant);
  if (selected) params.set("demo", selected);
  if (requestedAttempt) params.set("attempt", requestedAttempt);
  const view = useRead<Review>(
    invalid || historyRequested ? null : `/api/v1/plant-check${params.size ? `?${params}` : ""}`,
  );
  const canonical = new URLSearchParams(view.location?.split("?")[1]);
  const demo = canonical.get("demo") ?? undefined;
  const plant = view.data?.evidence.plant.id;
  const canonicalAttempt = canonical.get("attempt");
  const showHistory =
    !invalid &&
    requestedPlant &&
    (historyRequested || (view.status === 409 && !pins.length && !requestedAttempt && !selected));
  const mismatch =
    view.data &&
    ((requestedPlant && plant !== requestedPlant) ||
      canonical.get("plant") !== plant ||
      (selected && selected !== demo) ||
      (!demo && canonicalAttempt !== view.data.evidence.id) ||
      (requestedAttempt && canonicalAttempt !== requestedAttempt) ||
      (pins.length === 1 && pins[0] !== view.data.input_sha256));
  useDeskTitle(
    invalid || mismatch ? "Case link unavailable" : showHistory ? "Plant attempt history" : "Plant review",
    view.data && !invalid && !mismatch
      ? [view.data.evidence.plant.name, view.data.evidence.id].join(" · ")
      : undefined,
  );
  return (
    <>
      <a className="skip" href="#workspace">
        Skip to plant review
      </a>
      <DeskHeader home="root" mode="Synthetic plant review" />
      <main id="workspace" className="plant-page" tabIndex={-1}>
        {url.searchParams.get("from") === "plants" || showHistory ? (
          <Link className="plant-return" href={fleetAddress(url)} state={{ plantReturn: requestedPlant }}>
            ← Back to plant results
          </Link>
        ) : !invalid && !mismatch && (view.data || (!pins.length && view.status === 404)) ? (
          <PlantDirectory url={url} current={plant} demo={demo} />
        ) : null}
        {invalid || mismatch ? (
          <div className="handoff-error">
            <h1>{invalid ? "Invalid case link" : "The plant case has changed"}</h1>
            <p role="alert">
              {invalid
                ? "Ask the reviewer for a fresh case link."
                : "Open the original case file to review this evidence."}
            </p>
            <a href="/plants">Choose a plant</a>
          </div>
        ) : showHistory ? (
          <AttemptHistory plant={requestedPlant} url={url} />
        ) : view.error ? (
          <div className="handoff-error">
            <h1>Plant review unavailable</h1>
            <p role="alert">
              {view.status === 401
                ? "Sign in to open this plant review."
                : view.status === 404
                  ? "This plant, attempt or scenario is unavailable in the current workspace."
                  : view.status === 409
                    ? "This plant has multiple recorded attempts. Ask the reviewer for the exact case link."
                    : view.error}
            </p>
            <button type="button" onClick={view.retry}>
              Retry
            </button>
          </div>
        ) : view.data ? (
          <Case
            key={view.data.input_sha256}
            review={view.data}
            demo={demo}
            available={view.demos?.split(",") ?? []}
            attemptCount={view.attemptCount}
            context={url}
          />
        ) : (
          <p role="status">Loading plant review…</p>
        )}
      </main>
    </>
  );
}
