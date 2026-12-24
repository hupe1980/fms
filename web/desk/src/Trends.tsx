// The measured load or busbar voltage of one channel. A gap stays a gap: nothing is drawn across a withdrawn,
// rejected or missing value, nor across a silence longer than a reading may be old.
import { useState } from "react";
import { reading as amount, instant, number, quantity } from "./format";
import { setParams, whole } from "./navigation";
import { type Schema, useRead } from "./read";
import { Disclosure, Empty, Failure, FIELD, Head, Loading, Panel, Partial, Status, Time } from "./ui";
import { t } from "./words";

type Channel = Schema["TrendChannel"];
type Series = Schema["TrendSeries"];
type Sample = Schema["TrendSample"];
type Context = { feeder: string; head: string; digest: string | null; liveAt?: string };

export const channelKey = ({ source, kind, target }: Channel) =>
  new URLSearchParams({ source, kind, target }).toString();

const matchesContext = (
  context: Context,
  response: { feeder: string; evidence_head: string; input_sha256: string | null },
) =>
  context.feeder === response.feeder &&
  (context.liveAt
    ? response.input_sha256 === null
    : response.evidence_head === context.head && response.input_sha256 === context.digest);

/**
 * Which recording a selection in the address belongs to. Another recording can reuse the same
 * channel and row names, so a selection made on it is ignored.
 */
const recordingOf = ({ feeder, head, digest }: Context) =>
  `${head.slice(0, 16)}-${digest?.slice(0, 16) ?? "log"}-${feeder}`;

const measured = (sample: Sample) => (sample.status === "observed" ? sample.value : null);
type Unit = Series["unit"];
const reading = (sample: Sample, unit: Unit) => {
  const value = measured(sample);
  return value === null ? t.trends.status[sample.status] : amount(value, unit);
};
/** EN 50160: the voltage customers are owed. A voltage is read against it, not against zero. */
const BAND = { low: 207, nominal: 230, high: 253 };

function Chart({
  samples,
  unit,
  selected,
  inspect,
  maxAgeSeconds,
  liveAt,
}: {
  samples: Sample[];
  unit: Unit;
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
  const volts = unit === "V";
  const low = Math.min(volts ? BAND.low - 5 : 0, ...values);
  const maximum = Math.max(volts ? BAND.high + 5 : 0, ...values);
  const high = maximum === low ? low + 1 : maximum;
  const position = (at: number) => (start === end ? 50 : 1 + (98 * (at - start)) / (end - start));
  const x = (i: number) => position(times[i]);
  const y = (v: number) => 93 - (86 * (v - low)) / (high - low);
  const middle = low < 0 && high > 0 ? 0 : (high + low) / 2;
  const crowded = y(middle) - y(high) < 12 || y(low) - y(middle) < 12;
  const ticks = volts ? [BAND.high, BAND.nominal, BAND.low] : crowded ? [high, low] : [high, middle, low];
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
  const legend = "inline-flex items-center gap-1.5";
  return (
    <figure className="min-w-0">
      <p className="mb-2 text-callout text-text-2">{t.trends.axis[unit]}</p>
      <div className="flex h-56 gap-2">
        <div className="num relative w-12 shrink-0 text-caption text-text-2" aria-hidden="true">
          {ticks.map((tick) => (
            <span key={tick} className="absolute right-0 -translate-y-1/2" style={{ top: `${y(tick)}%` }}>
              {number(tick, 2)}
            </span>
          ))}
        </div>
        <svg
          className="plot min-w-0 flex-1"
          role="img"
          aria-label={
            values.length
              ? t.trends.summary(
                  t.trends.quantity[unit],
                  number(values.length),
                  amount(Math.max(...values), unit),
                  amount(Math.min(...values), unit),
                )
              : t.trends.summaryEmpty(t.trends.quantity[unit])
          }
          onPointerDown={(event) => {
            const bounds = event.currentTarget.getBoundingClientRect();
            const at = ((event.clientX - bounds.left) / bounds.width) * 100;
            inspect(
              times.reduce(
                (best, _, index) => (Math.abs(x(index) - at) < Math.abs(x(best) - at) ? index : best),
                0,
              ),
            );
          }}
        >
          {silent.map((gap) => (
            <rect
              key={gap.from}
              className="trend-silence"
              x={`${gap.from}%`}
              y="0%"
              width={`${gap.until - gap.from}%`}
              height="100%"
            />
          ))}
          {ticks.map((v) => (
            <line
              key={v}
              x1="0"
              x2="100%"
              y1={`${y(v)}%`}
              y2={`${y(v)}%`}
              className={v === 0 ? "trend-zero" : volts && v !== BAND.nominal ? "trend-band" : "trend-grid"}
            />
          ))}
          <line className="trend-cursor" x1={`${x(selected)}%`} x2={`${x(selected)}%`} y1="0%" y2="100%" />
          {samples.slice(1).map((s, i) => {
            const previous = measured(samples[i]);
            const current = measured(s);
            return previous !== null &&
              current !== null &&
              inOrder[i] &&
              inOrder[i + 1] &&
              times[i + 1] - times[i] <= ageLimit ? (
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
              <line key={s.row_id} className="trend-gap" x1={`${x(i)}%`} x2={`${x(i)}%`} y1="0%" y2="100%" />
            ) : (
              <circle key={s.row_id} className="trend-dot" cx={`${x(i)}%`} cy={`${y(value)}%`} r="3.5" />
            );
          })}
          {selectedValue !== null && (
            <circle className="trend-ring" cx={`${x(selected)}%`} cy={`${y(selectedValue)}%`} r="7" />
          )}
        </svg>
      </div>
      <div className="trend-time-axis num mt-1 flex justify-between gap-4 pl-14 text-caption text-text-2">
        <time dateTime={new Date(start).toISOString()}>{instant(start)}</time>
        {end !== start && <time dateTime={new Date(end).toISOString()}>{instant(end)}</time>}
      </div>
      <figcaption className="mt-2 flex flex-wrap gap-x-5 gap-y-1 text-callout text-text-2">
        <span className={legend}>
          <i className="size-2 rounded-full bg-chart-1" /> {t.trends.measurement}
        </span>
        {gaps && (
          <span className={legend}>
            <i className="h-3 border-l-2 border-dashed border-critical" /> {t.trends.unavailable}
          </span>
        )}
        {silent.length > 0 && (
          <span className={legend}>
            <i className="h-3 w-4 bg-fill-strong" /> {t.trends.silence(quantity(maxAgeSeconds / 60, "min"))}
          </span>
        )}
        <span>{t.trends.zone}</span>
      </figcaption>
    </figure>
  );
}

function Observations({
  series,
  liveAt,
  row,
  remember,
}: {
  series: Series;
  liveAt?: string;
  row?: string;
  remember: (row?: string) => void;
}) {
  const [liveRow, setLiveRow] = useState<string>();
  const pinned = liveAt ? liveRow : row;
  const { samples, unit } = series;
  if (!samples.length) return <p className="py-6 text-text-2">{t.trends.empty}</p>;
  const last = samples.length - 1;
  const found = samples.findIndex((s) => s.row_id === pinned);
  const index = found < 0 ? last : found;
  const sample = samples[index];
  const inspect = (i: number) => {
    const chosen = i === last ? undefined : samples[i].row_id;
    if (liveAt) setLiveRow(chosen);
    else remember(chosen);
  };
  return (
    <div className="grid gap-4">
      <div className="grid gap-x-6 gap-y-4 lg:grid-cols-[minmax(0,1fr)_14rem]">
        <Chart
          samples={samples}
          unit={unit}
          selected={index}
          inspect={inspect}
          maxAgeSeconds={series.max_age_seconds}
          liveAt={liveAt}
        />
        <div className="trend-inspector grid content-start gap-1">
          <span className="text-callout text-text-2">
            {index === last ? t.trends.last : t.trends.selected}
          </span>
          <strong className="trend-value num text-large-title font-semibold">{reading(sample, unit)}</strong>
          <span className="text-callout text-text-2">
            <Time at={sample.at} />
          </span>
          {!liveAt && <span className="text-callout text-text-2">{t.trends.sourceRow(sample.row_id)}</span>}
          {samples.length > 1 && (
            <label className="mt-2 grid gap-1 text-callout text-text-2">
              <span className="flex justify-between">
                <span>{t.trends.inspect}</span>
                <span className="num">
                  {number(index + 1)} / {number(samples.length)}
                </span>
              </span>
              <input
                type="range"
                min={1}
                max={samples.length}
                value={index + 1}
                aria-label={t.trends.inspect}
                aria-valuetext={t.trends.eventText(
                  number(index + 1),
                  instant(sample.at),
                  reading(sample, unit),
                )}
                onChange={(e) => inspect(whole(e.currentTarget.value, 1) - 1)}
                className="min-h-6 w-full"
              />
            </label>
          )}
        </div>
      </div>
      <Disclosure summary={t.trends.exact}>
        <div className="grid gap-2">
          {samples.length < series.total && (
            <Partial>{t.trends.latestOf(number(samples.length), number(series.total))}</Partial>
          )}
          {/* biome-ignore lint/a11y/noNoninteractiveTabindex: The list scrolls inside its own box by keyboard. */}
          <ul aria-label={t.trends.order} tabIndex={0} className="max-h-96 overflow-y-auto">
            {samples
              .slice()
              .reverse()
              .map((s) => (
                <li
                  key={s.row_id}
                  className="grid gap-x-4 border-t border-separator py-1.5 sm:grid-cols-[8rem_minmax(0,1fr)]"
                >
                  <div>
                    {measured(s) === null ? (
                      <Status tone={s.status === "rejected" ? "critical" : undefined}>
                        {reading(s, unit)}
                      </Status>
                    ) : (
                      <strong className="num font-semibold">{reading(s, unit)}</strong>
                    )}
                    <span className="block text-caption text-text-2">{s.row_id}</span>
                  </div>
                  <div className="text-callout text-text-2">
                    <div>
                      {t.trends.eventTime} <Time at={s.at} />
                    </div>
                    <div>
                      {t.trends.admitted} <Time at={s.arrived_at} />
                    </div>
                  </div>
                </li>
              ))}
          </ul>
        </div>
      </Disclosure>
    </div>
  );
}

const KIND: Record<Channel["kind"], () => string> = {
  asset: () => t.trends.asset,
  connection: () => t.trends.premises,
  busbar: () => t.trends.busbar,
};

/** The channel and reading on show live in the address, scoped to the recording they name. */
export function Trends({ url, ...context }: Context & { url: URL }) {
  const params = url.searchParams;
  const mine = context.liveAt || params.get("of") === recordingOf(context);
  const choice = (mine && params.get("channel")) || "";
  const row = (mine && params.get("row")) || undefined;
  const remember = (channel: string, chosen?: string) =>
    setParams({ channel, row: chosen, of: context.liveAt ? undefined : recordingOf(context) });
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
  const failed = directory.problem ? directory : series.problem ? series : undefined;
  return (
    <Panel className="trends" aria-labelledby="trend-title">
      <Head id="trend-title" title={t.trends.title} focusable>
        {channels.length > 0 && (
          <label className="flex max-w-full flex-wrap items-center gap-2 text-callout text-text-2">
            {t.trends.channel}
            <select className={FIELD} value={key ?? ""} onChange={(e) => remember(e.currentTarget.value)}>
              {!selected && (
                <option value="" disabled>
                  {t.trends.channelGone}
                </option>
              )}
              {channels.map((channel) => (
                <option key={channelKey(channel)} value={channelKey(channel)}>
                  {channel.target} · {KIND[channel.kind]()} · {channel.source}
                </option>
              ))}
            </select>
          </label>
        )}
      </Head>
      {mismatch ? (
        <Failure what={t.trends.mismatch} />
      ) : directory.problem?.status === 404 ? (
        <Empty title={t.trends.none}>
          <p>{t.trends.noneNext}</p>
          <p>
            <code>fmsd serve --demo feeder-trends</code>
          </p>
        </Empty>
      ) : failed ? (
        <Failure what={t.states.trendFailed} problem={failed.problem} onRetry={failed.retry} />
      ) : directory.data && !selected ? (
        <p className="py-6 text-text-2">{choice ? t.trends.channelUnavailable : t.trends.noChannels}</p>
      ) : !series.data ? (
        <Loading rows={6} />
      ) : (
        <Observations
          key={key}
          series={series.data}
          liveAt={context.liveAt}
          row={row}
          remember={(chosen) => key && remember(key, chosen)}
        />
      )}
    </Panel>
  );
}
