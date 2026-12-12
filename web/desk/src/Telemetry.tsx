import { useEffect, useState } from "react";
import { DeskHeader } from "./DeskHeader";
import { type Schema, time } from "./read";
import { useDeskTitle } from "./replay-navigation";
import { channelKey, Trends } from "./Trends";

type Snapshot = Schema["TelemetrySnapshot"];
type Point = Schema["TelemetryPoint"];

function useTelemetry() {
  const [data, setData] = useState<Snapshot>();
  const [error, setError] = useState("");
  const [paused, setPaused] = useState(false);

  useEffect(() => {
    if (paused) return;
    const controller = new AbortController();
    let timer: number | undefined;
    async function read() {
      let again = true;
      try {
        const response = await fetch("/api/v1/telemetry", {
          credentials: "same-origin",
          cache: "no-store",
          signal: AbortSignal.any([controller.signal, AbortSignal.timeout(6000)]),
        });
        if (!response.ok) {
          throw Error(
            response.status === 401
              ? "Sign in to monitor this feeder."
              : `Telemetry request failed (HTTP ${response.status}).`,
          );
        }
        const snapshot: Snapshot = await response.json();
        if (controller.signal.aborted) return;
        setData(snapshot);
        setError("");
        again = snapshot.capture === "recording";
      } catch (cause) {
        if (controller.signal.aborted) return;
        setData(undefined);
        setError(cause instanceof Error ? cause.message : "Unable to read the telemetry snapshot.");
      } finally {
        if (again && !controller.signal.aborted) timer = window.setTimeout(read, 2000);
      }
    }
    void read();
    return () => {
      controller.abort();
      window.clearTimeout(timer);
    };
  }, [paused]);
  return { data, error, paused, toggle: () => setPaused((v) => !v) };
}

function Stamp({ at, exact = false }: { at: string | null; exact?: boolean }) {
  return at ? <time dateTime={at}>{exact ? at : time(at)}</time> : <span>—</span>;
}

const freshLabels = { fresh: "Fresh", stale: "Stale", waiting: "Awaiting sample", rejected: "Rejected" };
const power = new Intl.NumberFormat("en-GB", { maximumSignificantDigits: 7 });
function sampleAge(measured: string | null, snapshotAt: string) {
  if (!measured) return "—";
  const seconds = Math.floor((Date.parse(snapshotAt) - Date.parse(measured)) / 1000);
  if (!Number.isFinite(seconds)) return "—";
  if (seconds < 0) return "Ahead of snapshot clock";
  if (seconds < 60) return `${seconds} s`;
  return `${Math.floor(seconds / 60)} min ${seconds % 60} s`;
}

function PointReading({
  point,
  snapshotAt,
  inspect,
}: {
  point: Point;
  snapshotAt: string;
  inspect: (point: Point) => void;
}) {
  const tone = point.freshness === "fresh" ? "confirmed" : point.freshness === "waiting" ? "" : "attention";
  return (
    <article aria-label={`${point.kind} ${point.target}`}>
      <header>
        <h3>{point.target}</h3>
        <span className={`outcome ${tone}`}>{freshLabels[point.freshness]}</span>
      </header>
      <small>
        {point.kind === "asset" ? "Grid asset" : "Premises"} · CA {point.ca} / IOA {point.ioa}
      </small>
      <p className="telemetry-reading">{point.kw === null ? "—" : `${power.format(point.kw)} kW`}</p>
      <dl>
        <dt>Quality</dt>
        <dd>{point.quality}</dd>
        <dt>Age at snapshot</dt>
        <dd>{sampleAge(point.measured_at, snapshotAt)}</dd>
        <dt>Measured</dt>
        <dd>
          <Stamp at={point.measured_at} exact />
        </dd>
        <dt>Arrived</dt>
        <dd>
          <Stamp at={point.arrived_at} exact />
        </dd>
      </dl>
      <button
        className="point-trend"
        type="button"
        onClick={() => {
          inspect(point);
          document.getElementById("trend-title")?.focus();
        }}
      >
        View trend
      </button>
    </article>
  );
}

const pageSize = 24;

function MeasurementPoints({ snapshot, inspect }: { snapshot: Snapshot; inspect: (point: Point) => void }) {
  const [query, setQuery] = useState("");
  const [page, setPage] = useState(0);
  const needle = query.trim().toLowerCase();
  const matches = snapshot.points.filter((p) =>
    `${p.target} ${p.kind} ${p.quality} ${p.freshness} CA ${p.ca} IOA ${p.ioa}`
      .toLowerCase()
      .includes(needle),
  );
  const pages = Math.ceil(matches.length / pageSize);
  const current = Math.max(0, Math.min(page, pages - 1));
  const offset = current * pageSize;
  return (
    <section aria-labelledby="points-title">
      <div className="section-heading">
        <h2 id="points-title">Measurement points</h2>
        <small>
          {snapshot.source} · Topology {snapshot.topology_revision}
        </small>
      </div>
      {snapshot.points.length > pageSize && (
        <div className="point-filter">
          <label>
            Find a point
            <input
              type="search"
              placeholder="Target, address or quality"
              value={query}
              onChange={(event) => {
                setPage(0);
                setQuery(event.target.value);
              }}
            />
          </label>
          <a href="#proposal-title">Jump to proposed limits</a>
        </div>
      )}
      {matches.length ? (
        <ul className="telemetry-points">
          {matches.slice(offset, offset + pageSize).map((point) => (
            <li key={`${point.ca}/${point.ioa}`}>
              <PointReading point={point} snapshotAt={snapshot.updated_at} inspect={inspect} />
            </li>
          ))}
        </ul>
      ) : (
        <p>No measurement points match your search.</p>
      )}
      {pages > 1 && (
        <nav className="point-pages" aria-label="Measurement point pages">
          <button type="button" onClick={() => setPage(current - 1)} disabled={!current}>
            Previous
          </button>
          <span>
            {offset + 1}–{Math.min(offset + pageSize, matches.length)} of {matches.length}
          </span>
          <button type="button" onClick={() => setPage(current + 1)} disabled={current + 1 >= pages}>
            Next
          </button>
        </nav>
      )}
      <small>Ignored observations · {snapshot.ignored}</small>
    </section>
  );
}

const causes = {
  relieve: "Relieve congestion",
  restore: "Restore capacity",
  renew: "Renew an existing limit",
  plan: "Apply a planning limit",
  operator: "Operator instruction",
};

const estimates = {
  pseudo: "Profile-based",
  reconciled: "Reconciled",
  measured: "All contributing inputs measured",
};

function ProposalReview({ proposal }: { proposal: Schema["TelemetryProposal"] }) {
  const constraint = proposal.constraint;
  const thermal = constraint.kind === "thermal";
  return (
    <details className="proposal-review">
      <summary>
        <span className="proposal-label">
          <strong>
            {proposal.target} · {power.format(proposal.limit_kw)} kW
          </strong>
          <small>
            {thermal
              ? `Constraint on ${proposal.asset}`
              : constraint.voltage_node
                ? `Voltage at node ${constraint.voltage_node}`
                : "Voltage constraint · node unrecorded"}
          </small>
        </span>
        <Stamp at={proposal.at} />
      </summary>
      <div className="proposal-body">
        <h3>{causes[proposal.cause]}</h3>
        <dl className="proposal-facts">
          <div>
            <dt>{thermal ? "Estimated load" : "Estimated voltage"}</dt>
            <dd>
              {power.format(constraint.estimate)} {constraint.unit}
            </dd>
          </div>
          <div>
            <dt>Decision threshold</dt>
            <dd>
              {power.format(constraint.threshold)} {constraint.unit}
            </dd>
          </div>
          <div>
            <dt>Estimate quality</dt>
            <dd>{estimates[constraint.quality]}</dd>
          </div>
          <div>
            <dt>Protected floor</dt>
            <dd>{proposal.floor_kw} kW</dd>
          </div>
          <div>
            <dt>Limit expires</dt>
            <dd>
              <Stamp at={proposal.valid_until} />
            </dd>
          </div>
        </dl>
        <h4>Measurements used at decision time</h4>
        {proposal.inputs.length > 0 ? (
          <ul className="proposal-inputs">
            {proposal.inputs.map((input) => (
              <li key={JSON.stringify([input.source, input.kind, input.target, input.measured_at])}>
                <div>
                  <strong>{input.target}</strong>
                  <small>
                    {input.kind === "asset" ? "Grid asset" : "Premises"} · {input.source}
                    {input.ca !== null && input.ioa !== null && ` · CA ${input.ca} / IOA ${input.ioa}`}
                  </small>
                </div>
                <strong>{input.kw === null ? "Value unavailable" : `${input.kw} kW`}</strong>
                <dl>
                  <dt>Measured</dt>
                  <dd>
                    <Stamp at={input.measured_at} exact />
                  </dd>
                  <dt>Arrived</dt>
                  <dd>{input.arrived_at ? <Stamp at={input.arrived_at} exact /> : "Unavailable"}</dd>
                </dl>
              </li>
            ))}
          </ul>
        ) : (
          <p>No measurement references recorded.</p>
        )}
        <p className="proposal-locator">
          {proposal.input_count > proposal.inputs.length &&
            `Showing ${proposal.inputs.length} of ${proposal.input_count} inputs. Full list in replay. `}
          Replay evidence record #{proposal.evidence_seq}
        </p>
      </div>
    </details>
  );
}

function EvidenceHead({ head }: { head: string }) {
  const [feedback, setFeedback] = useState<{ head: string; text: string }>();
  async function copy() {
    try {
      await navigator.clipboard.writeText(head);
      setFeedback({ head, text: "Evidence head copied." });
    } catch {
      setFeedback({ head, text: "Select and copy the evidence head shown above." });
    }
  }
  return (
    <details className="profile-trace">
      <summary>Evidence head</summary>
      <div className="telemetry-head">
        <code>{head}</code>
        <button type="button" onClick={copy}>
          Copy evidence head
        </button>
      </div>
      {feedback?.head === head && (
        <p role="status" className="copy-status">
          {feedback.text}
        </p>
      )}
    </details>
  );
}

function Readings({ snapshot }: { snapshot: Snapshot }) {
  const selection = useState("");
  return (
    <>
      <Trends
        selection={selection}
        feeder={snapshot.feeder}
        head={snapshot.head}
        digest={null}
        liveAt={snapshot.updated_at}
      />
      <MeasurementPoints
        snapshot={snapshot}
        inspect={(point) =>
          selection[1](
            channelKey({
              source: snapshot.source,
              kind: point.kind,
              target: point.target,
            }),
          )
        }
      />
      <section aria-labelledby="proposal-title">
        <div className="section-heading">
          <h2 id="proposal-title" tabIndex={-1}>
            Proposed limits
          </h2>
          <small>
            Last decision tick · <Stamp at={snapshot.last_tick_at} />
          </small>
        </div>
        {snapshot.proposals.length ? (
          <>
            <p>
              Showing the latest {snapshot.proposals.length} of {snapshot.proposal_count}.
            </p>
            <ol className="telemetry-proposals">
              {snapshot.proposals
                .slice()
                .reverse()
                .map((proposal) => (
                  <li key={proposal.evidence_seq}>
                    <ProposalReview proposal={proposal} />
                  </li>
                ))}
            </ol>
          </>
        ) : (
          <p>No limits proposed in this capture.</p>
        )}
      </section>
      <EvidenceHead head={snapshot.head} />
    </>
  );
}

export function Telemetry() {
  useDeskTitle("Live telemetry");
  const { data, error, paused, toggle } = useTelemetry();
  const capture = { recording: "Recording", complete: "Capture complete", failed: "Capture failed" };
  return (
    <>
      <a href="#workspace" className="skip">
        Skip to telemetry
      </a>
      <DeskHeader home="none" mode="Shadow mode" />
      <main id="workspace" tabIndex={-1} className="telemetry-page">
        <div className="overview">
          <div>
            <p className="eyebrow">IEC 104 telemetry</p>
            <h1>{data?.feeder ?? "Feeder telemetry"}</h1>
            <p>Shadow decisions only. Field dispatch is disabled.</p>
          </div>
          {data?.capture === "recording" && (
            <button type="button" onClick={toggle}>
              {paused ? "Resume updates" : "Pause updates"}
            </button>
          )}
        </div>
        {error ? (
          <div className="telemetry-notice" role="alert">
            <p>Desk feed unavailable. {error}</p>
            <small>Retrying automatically.</small>
          </div>
        ) : data ? (
          <>
            <p className="telemetry-state" role="status">
              {paused ? "Display paused" : capture[data.capture]} · Station {data.connection}
            </p>
            <p
              className={
                data.transport.includes("refused")
                  ? "telemetry-transport telemetry-transport-refused"
                  : "telemetry-transport"
              }
              title="How the station is reached"
            >
              {data.transport}
            </p>
            <small>
              Snapshot · <Stamp at={data.updated_at} />
            </small>
            {data.diagnostic && <p className="telemetry-notice">{data.diagnostic}</p>}
            {data.msb ? (
              <p className="telemetry-transport" title="Commissioned MSB (Control Measures)">
                MSB {new URL(data.msb.destination).host} · {data.msb.sent} sent · {data.msb.accepted} accepted
                · {data.msb.confirmed} confirmed
                {data.msb.refused > 0 && ` · ${data.msb.refused} refused`}
                {data.msb.withheld > 0 && ` · ${data.msb.withheld} withheld`}
                {data.msb.unresolved > 0 && ` · ${data.msb.unresolved} unresolved`}
                {data.msb.last_issue_seconds != null &&
                  ` · last issue ${Math.round(data.msb.last_issue_seconds)} s of 300 s`}
              </p>
            ) : (
              <p className="telemetry-transport" title="Nothing is sent without --msb">
                Shadow only · nothing is sent
              </p>
            )}
            <Readings
              key={JSON.stringify([data.feeder, data.topology_revision, data.source])}
              snapshot={data}
            />
          </>
        ) : (
          <p role="status">Connecting to the feeder desk…</p>
        )}
      </main>
    </>
  );
}
