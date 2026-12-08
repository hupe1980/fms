import { useState, useSyncExternalStore } from "react";
import { type Schema, useRead } from "./read";

type Channel = Schema["TrendChannel"];
type Series = Schema["TrendSeries"];
type Sample = Schema["TrendSample"];
type Context = { feeder: string; head: string; digest: string | null; liveAt?: string };

const number = new Intl.NumberFormat("en-GB", { maximumSignificantDigits: 6 });
const clock = new Intl.DateTimeFormat("en-GB", {
  timeZone: "UTC",
  day: "2-digit",
  month: "short",
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
});
const states = { observed: "Observed", rejected: "Rejected", withdrawn: "Withdrawn", missing: "Missing" };

export function channelKey({ source, kind, target }: Channel) {
  return new URLSearchParams({ source, kind, target }).toString();
}

function matchesContext(
  context: Context,
  response: { feeder: string; evidence_head: string; input_sha256: string | null },
) {
  return (
    context.feeder === response.feeder &&
    (context.liveAt
      ? response.input_sha256 === null
      : response.evidence_head === context.head && response.input_sha256 === context.digest)
  );
}

type ReplayCursor = {
  feeder: string;
  evidence_head: string;
  input_sha256: string | null;
  channel: string;
  row?: string;
};

function subscribeCursor(update: () => void) {
  window.addEventListener("popstate", update);
  return () => window.removeEventListener("popstate", update);
}

function readCursor(): ReplayCursor | null {
  return window.history.state?.replayTrend ?? null;
}

function rememberCursor(context: Context, channel: string, row?: string) {
  const cursor: ReplayCursor = {
    feeder: context.feeder,
    evidence_head: context.head,
    input_sha256: context.digest,
    channel,
    row,
  };
  window.history.replaceState({ ...window.history.state, replayTrend: cursor }, "");
  window.dispatchEvent(new PopStateEvent("popstate"));
}

function measured(sample: Sample) {
  return sample.status === "observed" ? sample.kw : null;
}

function Chart({
  samples,
  selected,
  inspect,
  maxAgeSeconds,
  liveAt,
}: {
  samples: Sample[];
  selected: number;
  inspect: (index: number) => void;
  maxAgeSeconds: number;
  liveAt?: string;
}) {
  const times = samples.map((s) => Date.parse(s.at));
  const start = Math.min(...times);
  const latest = Math.max(...times);
  const snapshot = liveAt ? Date.parse(liveAt) : latest;
  const ageLimit = maxAgeSeconds * 1000;
  const end = snapshot - latest > ageLimit ? snapshot : latest;
  const values = samples.flatMap((s) => {
    const value = measured(s);
    return value === null ? [] : [value];
  });
  const low = Math.min(0, ...values);
  const maximum = Math.max(0, ...values);
  const high = maximum === low ? low + 1 : maximum;
  const position = (at: number) => (start === end ? 50 : 3 + (94 * (at - start)) / (end - start));
  const x = (i: number) => position(times[i]);
  const y = (v: number) => 90 - (80 * (v - low)) / (high - low);
  const middle = low < 0 && high > 0 ? 0 : (high + low) / 2;
  const ticks = [high, middle, low];
  const gaps = samples.some((s) => measured(s) === null);
  const ordered = [...new Set([...times, end])].sort((a, b) => a - b);
  const silent = ordered.flatMap((at, i) => {
    const expires = at + ageLimit;
    return expires < ordered[i + 1] ? [{ from: position(expires), until: position(ordered[i + 1]) }] : [];
  });
  // A delayed or repeated source instant stays individually inspectable.
  let watermark = Number.NEGATIVE_INFINITY;
  const inOrder = times.map((at) => {
    const newer = at > watermark;
    watermark = Math.max(at, watermark);
    return newer;
  });
  const selectedValue = measured(samples[selected]);
  return (
    <figure className="trend-figure">
      <div className="trend-axis-title">Active power (kW) · import + / export −</div>
      <div className="trend-chart">
        <div className="trend-ticks" aria-hidden="true">
          {ticks.map((tick, index) => (
            <span
              key={tick}
              className="trend-tick"
              style={{
                top: `${y(tick)}%`,
                visibility:
                  index === 1 && (y(tick) - y(high) < 12 || y(low) - y(tick) < 12) ? "hidden" : "visible",
              }}
            >
              {number.format(tick)}
            </span>
          ))}
        </div>
        <svg
          className="trend-svg"
          role="img"
          aria-label={`Active power over time, ${values.length} measured values. Exact readings follow the chart.`}
          onPointerDown={(event) => {
            const bounds = event.currentTarget.getBoundingClientRect();
            const at = ((event.clientX - bounds.left) / bounds.width) * 100;
            const nearest = times.reduce(
              (best, _, index) => (Math.abs(x(index) - at) < Math.abs(x(best) - at) ? index : best),
              0,
            );
            inspect(nearest);
          }}
        >
          <title>Active power observations by event time</title>
          {silent.map((gap) => (
            <rect
              key={gap.from}
              className="trend-silence"
              x={`${gap.from}%`}
              y="7%"
              width={`${gap.until - gap.from}%`}
              height="86%"
            />
          ))}
          {ticks.map((v) => (
            <line
              key={v}
              x1="0"
              x2="100%"
              y1={`${y(v)}%`}
              y2={`${y(v)}%`}
              className={v === 0 ? "trend-zero" : "trend-grid"}
            />
          ))}
          {samples.slice(1).map((s, i) => {
            const previous = measured(samples[i]);
            const current = measured(s);
            const elapsed = times[i + 1] - times[i];
            return previous !== null &&
              current !== null &&
              inOrder[i] &&
              inOrder[i + 1] &&
              elapsed <= ageLimit ? (
              <line
                key={s.row_id}
                className="trend-guide"
                x1={`${x(i)}%`}
                x2={`${x(i + 1)}%`}
                y1={`${y(previous)}%`}
                y2={`${y(current)}%`}
              />
            ) : null;
          })}
          {samples.map((s, i) => {
            const value = measured(s);
            return value === null ? (
              <line key={s.row_id} className="trend-gap" x1={`${x(i)}%`} x2={`${x(i)}%`} y1="7%" y2="93%" />
            ) : (
              <circle key={s.row_id} className="trend-dot" cx={`${x(i)}%`} cy={`${y(value)}%`} r="3.8" />
            );
          })}
          <line className="trend-cursor" x1={`${x(selected)}%`} x2={`${x(selected)}%`} y1="2%" y2="98%" />
          {selectedValue !== null && (
            <circle className="trend-ring" cx={`${x(selected)}%`} cy={`${y(selectedValue)}%`} r="7" />
          )}
        </svg>
      </div>
      <div className="trend-time-axis">
        <time dateTime={new Date(start).toISOString()}>{clock.format(start)}</time>
        {end !== start && <time dateTime={new Date(end).toISOString()}>{clock.format(end)}</time>}
      </div>
      <figcaption>
        <span className="trend-legend-dot" /> Measurement
        {gaps && (
          <>
            <span className="trend-legend-gap" /> Unavailable
          </>
        )}
        {silent.length > 0 && (
          <>
            <span className="trend-legend-silence" /> No events for over {maxAgeSeconds / 60} min
          </>
        )}
        <span className="trend-zone">Event time · UTC</span>
      </figcaption>
    </figure>
  );
}

function Observations({
  series,
  liveAt,
  replayRow,
  remember,
}: {
  series: Series;
  liveAt?: string;
  replayRow?: string;
  remember: (row?: string) => void;
}) {
  const [liveRow, setLiveRow] = useState<string>();
  const pinned = liveAt ? liveRow : replayRow;
  const { samples } = series;
  if (!samples.length) return <p>No observations recorded for this channel yet.</p>;
  const last = samples.length - 1;
  const found = samples.findIndex((s) => s.row_id === pinned);
  const index = found < 0 ? last : found;
  const sample = samples[index];
  const value = measured(sample);
  const inspect = (i: number) => {
    const row = i === last ? undefined : samples[i].row_id;
    if (liveAt) setLiveRow(row);
    else remember(row);
  };
  return (
    <>
      <div className="trend-panel">
        <Chart
          samples={samples}
          selected={index}
          inspect={inspect}
          maxAgeSeconds={series.max_age_seconds}
          liveAt={liveAt}
        />
        <div className="trend-inspector">
          <span className="trend-selection">{index === last ? "Last admitted event" : "Selected event"}</span>
          <strong className="trend-value">
            {value === null ? (
              states[sample.status]
            ) : (
              <>
                {number.format(value)} <small className="trend-unit">kW</small>
              </>
            )}
          </strong>
          <time className="trend-instant" dateTime={sample.at}>
            {sample.at}
          </time>
          {!liveAt && <small>Source row · {sample.row_id}</small>}
          {samples.length > 1 && (
            <label className="trend-scrubber">
              Inspect event{" "}
              <span>
                {index + 1} / {samples.length}
              </span>
              <input
                type="range"
                min={1}
                max={samples.length}
                value={index + 1}
                aria-label="Inspect event"
                aria-valuetext={`Event ${index + 1}, ${sample.at}, ${value === null ? states[sample.status] : `${value} kW`}`}
                onChange={(e) => inspect(Number(e.currentTarget.value) - 1)}
              />
            </label>
          )}
        </div>
      </div>
      <details className="trend-details">
        <summary>
          Exact readings{" "}
          <span>
            {samples.length === series.total ? samples.length : `Latest ${samples.length} of ${series.total}`}
          </span>
        </summary>
        <ul aria-label="Readings in admission order">
          {samples
            .slice()
            .reverse()
            .map((s) => (
              <li key={s.row_id}>
                <div>
                  <strong>{measured(s) === null ? states[s.status] : `${s.kw} kW`}</strong>
                  <small>{s.row_id}</small>
                </div>
                <dl>
                  <dt>Event time</dt>
                  <dd>
                    <time dateTime={s.at}>{s.at}</time>
                  </dd>
                  <dt>Admitted</dt>
                  <dd>
                    <time dateTime={s.arrived_at}>{s.arrived_at}</time>
                  </dd>
                </dl>
              </li>
            ))}
        </ul>
      </details>
    </>
  );
}

export function Trends({ selection, ...context }: Context & { selection?: [string, (key: string) => void] }) {
  const localSelection = useState("");
  const [liveChoice, setLiveChoice] = selection ?? localSelection;
  const cursor = useSyncExternalStore(subscribeCursor, readCursor);
  const replay = !context.liveAt && cursor && matchesContext(context, cursor) ? cursor : null;
  const choice = context.liveAt ? liveChoice : (replay?.channel ?? "");
  const directory = useRead<Schema["TrendDirectory"]>("/api/v1/trends");
  const valid = directory.data && matchesContext(context, directory.data);
  const channels = (valid && directory.data?.channels) || [];
  const selected = choice
    ? channels.find((channel) => channelKey(channel) === choice)
    : (channels.find((channel) => channel.kind === "asset") ?? channels[0]);
  const key = selected && channelKey(selected);
  const series = useRead<Series>(key ? `/api/v1/trends/series?${key}` : null, context.liveAt);
  const mismatch =
    (directory.data && !valid) ||
    (series.data && (!matchesContext(context, series.data) || channelKey(series.data.channel) !== key));
  return (
    <section className="trends" aria-labelledby="trend-title">
      <div className="trend-heading">
        <h2 id="trend-title" tabIndex={-1}>
          Active power trend
        </h2>
        {channels.length > 0 && (
          <label>
            Measurement channel
            <select
              value={key ?? ""}
              onChange={(e) => {
                if (context.liveAt) setLiveChoice(e.currentTarget.value);
                else rememberCursor(context, e.currentTarget.value);
              }}
            >
              {!selected && (
                <option value="" disabled>
                  Channel unavailable
                </option>
              )}
              {channels.map((channel) => (
                <option key={channelKey(channel)} value={channelKey(channel)}>
                  {channel.target} · {channel.kind === "asset" ? "Grid asset" : "Premises"} · {channel.source}
                </option>
              ))}
            </select>
          </label>
        )}
      </div>
      {mismatch ? (
        <p role="alert">
          Trend data belongs to a different feeder, channel or replay. Reload this workspace to verify the
          source.
        </p>
      ) : directory.status === 404 ? (
        <p>
          This recording has no measurement series. Open a feeder export or run{" "}
          <code>fmsd serve --demo feeder-trends</code> to explore a measured load curve.
        </p>
      ) : directory.error || series.error ? (
        <p>
          {directory.error ?? series.error}{" "}
          <button type="button" onClick={directory.error ? directory.retry : series.retry}>
            Retry trend
          </button>
        </p>
      ) : !directory.data ? (
        <p>Loading measurement channels…</p>
      ) : !selected ? (
        <p>
          {choice ? "The selected measurement channel is unavailable." : "No measurement channels recorded."}
        </p>
      ) : !series.data ? (
        <p>Loading readings…</p>
      ) : (
        <Observations
          key={key}
          series={series.data}
          liveAt={context.liveAt}
          replayRow={replay?.channel === key ? replay?.row : undefined}
          remember={(row) => {
            if (key) rememberCursor(context, key, row);
          }}
        />
      )}
    </section>
  );
}
