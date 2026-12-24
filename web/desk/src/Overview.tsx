// The feeder at a glance: what is open, whether the grid state is known at all, the topology,
// the measured load and what the recording holds.
import { Coverage } from "./Coverage";
import { number, percent } from "./format";
import { Network } from "./Network";
import { address, Link } from "./navigation";
import type { Schema } from "./read";
import { Trends } from "./Trends";
import { Empty, Figure, Head, Jump, Onward, Panel, Status, Time, Title } from "./ui";
import { t } from "./words";

type View = Schema["FeederView"];

export const MissingModel = () => (
  <Panel>
    <Empty title={t.overview.noModel}>
      <p className="measure">{t.overview.noModelNext}</p>
      <p>
        <code>fmsd serve --bundle FILE</code>
      </p>
      <Onward href="/incidents">{t.overview.explore}</Onward>
    </Empty>
  </Panel>
);

function Glance({ view }: { view: View }) {
  const { source, model } = view;
  const recorded = !source.commissioning_only;
  return (
    <Panel aria-label={t.overview.label}>
      <div className="flex h-full flex-wrap content-between items-end justify-between gap-x-10 gap-y-4">
        <dl className="flex flex-wrap gap-x-12 gap-y-3">
          {recorded && <Figure label={t.overview.open}>{number(source.open_conditions)}</Figure>}
          {recorded && (
            <Figure label={<Link href="/incidents">{t.overview.incidents}</Link>}>
              {number(source.incident_count)}
            </Figure>
          )}
          {model && (
            <Figure label={<Link href="/master-data">{t.overview.premises}</Link>}>
              {number(model.premises_count)}
            </Figure>
          )}
          {model && <Figure label={t.overview.devices}>{number(model.device_count)}</Figure>}
        </dl>
        <div className="flex flex-wrap gap-x-5 gap-y-1">
          {view.featured_incident && (
            <Onward href={address(view.featured_incident, "", 0, 0, source)}>{t.overview.investigate}</Onward>
          )}
          {recorded && <Jump to="trend-title">{t.overview.trendJump}</Jump>}
        </div>
      </div>
    </Panel>
  );
}

const percentWidth = (share: number) => `${100 * Math.min(1, Math.max(0, share))}%`;
const REQUIRED: Record<string, number> = { feeders: 0.15, transformer: 0.3, none: 0.7 };

/** FNN Table 1: is the grid state determinable, and what is missing if not. */
function Determinability({ view }: { view: View }) {
  const d = view.determinable;
  if (!d) return null;
  const required = d.required ?? REQUIRED[d.setup] ?? 0;
  return (
    <Panel aria-labelledby="determinable-title">
      <h2 id="determinable-title" className="mb-3">
        <Status tone={d.determinable ? "done" : "critical"}>
          <span className="whitespace-normal">
            {d.determinable ? t.overview.determinable : t.overview.notDeterminable}
          </span>
        </Status>
      </h2>
      <p>
        {t.overview.share}:{" "}
        <strong className="font-semibold">{t.overview.shareOf(percent(d.share), percent(required))}</strong>
      </p>
      <div aria-hidden="true" className="relative my-3 h-1.5 max-w-md rounded-full bg-fill-strong">
        <div
          className={`h-full rounded-full ${d.determinable ? "bg-done" : "bg-critical"}`}
          style={{ width: percentWidth(d.share) }}
        />
        <div
          className="absolute -inset-y-1 w-0.5 -translate-x-1/2 bg-text"
          style={{ left: percentWidth(required) }}
        />
      </div>
      <p className="text-callout text-text-2">
        {t.overview.station}: {t.overview.setup[d.setup] ?? d.setup} · {t.overview.source} ·{" "}
        {t.overview.since} <Time at={d.since} /> ·{" "}
        <Link href={address(undefined, "Grid state not determinable", 0, 0, view.source)}>
          {t.overview.evidence(d.seq)}
        </Link>
      </p>
    </Panel>
  );
}

/** Openings by kind. The bar repeats the count beside it. */
function Recorded({ activity }: { activity: View["activity"] }) {
  const rows = Object.entries(activity).sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]));
  const most = rows[0]?.[1] ?? 1;
  return (
    <Panel aria-labelledby="activity-title">
      <Head id="activity-title" title={t.overview.recorded} />
      {rows.length ? (
        <ul className="grid gap-3">
          {rows.map(([title, count]) => (
            <li key={title}>
              <div className="flex justify-between gap-3">
                <Link href={address(undefined, title)}>
                  <Title>{title}</Title>
                </Link>
                <strong className="num font-semibold">{number(count)}</strong>
              </div>
              <div aria-hidden="true" className="mt-1 h-1 rounded-full bg-fill">
                <div
                  className="h-full rounded-full bg-chart-1"
                  style={{ width: `${(100 * count) / most}%` }}
                />
              </div>
            </li>
          ))}
        </ul>
      ) : (
        <p className="text-text-2">{t.overview.noneRecorded}</p>
      )}
    </Panel>
  );
}

export function Overview({ view, url }: { view: View; url: URL }) {
  const { source } = view;
  const digest = source.input_sha256 ?? null;
  return (
    <>
      <div className={view.determinable ? "grid gap-4 xl:grid-cols-2" : ""}>
        <Glance view={view} />
        <Determinability view={view} />
      </div>
      {view.model ? <Network model={view.model} params={url.searchParams} /> : <MissingModel />}
      {!source.commissioning_only && (
        <div className="grid items-start gap-4 xl:grid-cols-[minmax(0,1fr)_20rem]">
          <Trends url={url} feeder={source.feeder} head={source.head} digest={digest} />
          <Recorded activity={view.activity} />
        </div>
      )}
      {digest && !source.commissioning_only && (
        <Coverage key={`${digest}/${source.head}`} digest={digest} head={source.head} />
      )}
    </>
  );
}
