// A live station in shadow mode: what it measures, how old that is, and what the decision core
// would propose. Nothing here is a command, and a proposal is never shown as an effect.
import { useEffect, useState } from "react";
import { kw, number, quantity, reading, sampleAge, seconds } from "./format";
import { setParams, whole } from "./navigation";
import type { Problem, Schema } from "./read";
import { Shell } from "./Shell";
import { channelKey, Trends } from "./Trends";
import {
  Button,
  Copy,
  Disclosure,
  Empty,
  Facts,
  Failure,
  Head,
  Jump,
  Loading,
  Notice,
  Outcome,
  Panel,
  Partial,
  Said,
  SearchField,
  Status,
  Time,
  Title,
  type Tone,
} from "./ui";
import { t } from "./words";

type Snapshot = Schema["TelemetrySnapshot"];
type Point = Schema["TelemetryPoint"];
const REFRESH = 2000;
const PATIENCE = 6000;
const PAGE = 24;
/** BK6-22-300 Anlage 1 Ziff. 4.2: from the grid result to the first issue. */
const ISSUE_SECONDS = 300;

/**
 * What the screen may say about now. Paused, it is the state at one moment. Without a feed the
 * live values are withdrawn, while everything opened, chosen or focused stays where it was.
 */
type Feed = "live" | "paused" | "lost";

/** Reads the snapshot every two seconds. */
function useTelemetry() {
  const [data, setData] = useState<Snapshot>();
  const [problem, setProblem] = useState<Problem>();
  const [paused, setPaused] = useState(false);
  useEffect(() => {
    if (paused) return;
    const controller = new AbortController();
    let timer: number | undefined;
    async function read() {
      let again = true;
      let failed: Problem = {};
      try {
        const response = await fetch("/api/v1/telemetry", {
          credentials: "same-origin",
          cache: "no-store",
          signal: AbortSignal.any([controller.signal, AbortSignal.timeout(PATIENCE)]),
        });
        if (!response.ok) {
          failed = { status: response.status };
          throw Error();
        }
        const snapshot: Snapshot = await response.json();
        if (controller.signal.aborted) return;
        setData(snapshot);
        setProblem(undefined);
        again = snapshot.capture === "recording";
      } catch {
        if (controller.signal.aborted) return;
        setProblem(failed);
      } finally {
        if (again && !controller.signal.aborted) timer = window.setTimeout(read, REFRESH);
      }
    }
    void read();
    return () => {
      controller.abort();
      window.clearTimeout(timer);
    };
  }, [paused]);
  const feed: Feed = paused ? "paused" : problem ? "lost" : "live";
  return { data, problem, feed, toggle: () => setPaused((v) => !v) };
}

const FRESHNESS: Record<Point["freshness"], Tone> = {
  fresh: "done",
  stale: "critical",
  waiting: "info",
  rejected: "critical",
};
const CONNECTION: Record<Snapshot["connection"], Tone> = {
  connecting: "info",
  connected: "done",
  disconnected: "critical",
  standby: "info",
};
const CAPTURE: Record<Snapshot["capture"], Tone> = {
  recording: "info",
  complete: "done",
  failed: "critical",
};

/** A state that is true now, was true when the display was paused, or is not known. */
function State({ feed, tone, children }: { feed: Feed; tone: Tone; children: string }) {
  if (feed === "live") return <Status tone={tone}>{children}</Status>;
  return <Status>{feed === "paused" ? t.telemetry.held(children) : t.telemetry.unknown}</Status>;
}

function PointReading({ point, snapshot, feed }: { point: Point; snapshot: Snapshot; feed: Feed }) {
  const lost = feed === "lost";
  const kind = t.telemetry.pointName[point.kind];
  return (
    <article
      aria-label={`${kind} ${point.target}`}
      className="grid h-full content-start gap-2 rounded-control border border-separator p-3"
    >
      <header className="flex flex-wrap items-start justify-between gap-2">
        <div className="min-w-0">
          <h3 className="text-headline">{point.target}</h3>
          <p className="text-caption text-text-2">
            {kind} · {t.telemetry.address(point.ca, point.ioa)}
          </p>
        </div>
        <State feed={feed} tone={FRESHNESS[point.freshness]}>
          {t.telemetry.freshness[point.freshness]}
        </State>
      </header>
      <p className="num text-title1 font-semibold">
        {lost || point.value === null ? "–" : reading(point.value, point.unit)}
      </p>
      <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-0.5 text-callout">
        <dt className="text-text-2">{t.telemetry.age}</dt>
        <dd>
          <span className="num">{lost ? "–" : sampleAge(point.measured_at, snapshot.updated_at)}</span>
        </dd>
        <dt className="text-text-2">{t.telemetry.quality}</dt>
        <dd>
          <Said>{point.quality}</Said>
        </dd>
        <dt className="text-text-2">{t.telemetry.measured}</dt>
        <dd>
          <Time at={point.measured_at} />
        </dd>
        <dt className="text-text-2">{t.telemetry.arrived}</dt>
        <dd>
          <Time at={point.arrived_at} />
        </dd>
      </dl>
      <div>
        <button
          type="button"
          aria-label={`${t.telemetry.viewTrend}: ${point.target}`}
          className="min-h-6 text-accent hover:underline"
          onClick={() => {
            setParams({ channel: channelKey({ ...point, source: snapshot.source }) });
            document.getElementById("trend-title")?.focus();
          }}
        >
          {t.telemetry.viewTrend}
        </button>
      </div>
    </article>
  );
}

function Points({ snapshot, url, feed }: { snapshot: Snapshot; url: URL; feed: Feed }) {
  const query = url.searchParams.get("q") ?? "";
  const needle = query.trim().toLowerCase();
  const matches = snapshot.points.filter((p) =>
    [
      p.target,
      t.telemetry.pointName[p.kind],
      p.quality,
      p.freshness,
      t.telemetry.freshness[p.freshness],
      `CA ${p.ca} IOA ${p.ioa}`,
    ]
      .join(" ")
      .toLowerCase()
      .includes(needle),
  );
  const pages = Math.ceil(matches.length / PAGE);
  const current = Math.max(1, Math.min(whole(url.searchParams.get("page"), 1), pages));
  const offset = (current - 1) * PAGE;
  const turn = (page: number) => setParams({ page: page > 1 ? String(page) : undefined });
  return (
    <Panel aria-labelledby="points-title">
      <Head
        id="points-title"
        title={t.telemetry.points}
        note={`${snapshot.source} · ${t.telemetry.topology(snapshot.topology_revision)}`}
      >
        {snapshot.points.length > PAGE && (
          <div className="flex w-full flex-wrap items-end gap-x-4 gap-y-2 sm:w-auto">
            <SearchField
              id="point-query"
              className="w-full sm:w-72"
              label={t.telemetry.findPoint}
              placeholder={t.telemetry.findHint}
              value={query}
              onChange={(e) => setParams({ q: e.target.value, page: undefined })}
            />
            <Jump to="proposal-title">{t.telemetry.toProposals}</Jump>
          </div>
        )}
      </Head>
      {matches.length ? (
        <ul className="grid gap-3 sm:grid-cols-[repeat(auto-fill,minmax(23rem,1fr))]">
          {matches.slice(offset, offset + PAGE).map((point) => (
            <li key={`${point.ca}/${point.ioa}`}>
              <PointReading point={point} snapshot={snapshot} feed={feed} />
            </li>
          ))}
        </ul>
      ) : (
        <p className="py-4 text-text-2">{t.telemetry.noMatch}</p>
      )}
      {pages > 1 && (
        <fieldset className="mt-3 flex items-center gap-3">
          <legend className="sr-only">{t.telemetry.pages}</legend>
          <Button onClick={() => turn(current - 1)} disabled={current === 1}>
            {t.states.previous}
          </Button>
          <span className="num">
            {t.states.range(
              number(offset + 1),
              number(Math.min(offset + PAGE, matches.length)),
              number(matches.length),
            )}
          </span>
          <Button onClick={() => turn(current + 1)} disabled={current >= pages}>
            {t.states.next}
          </Button>
        </fieldset>
      )}
      {snapshot.ignored > 0 && (
        <div className="mt-3">
          <Partial>{t.telemetry.ignored(number(snapshot.ignored))}</Partial>
        </div>
      )}
    </Panel>
  );
}

function Proposal({ proposal }: { proposal: Schema["TelemetryProposal"] }) {
  const { constraint, inputs } = proposal;
  const thermal = constraint.kind === "thermal";
  const value = (v: number) => (constraint.unit === "kW" ? kw(v) : quantity(v, constraint.unit));
  return (
    <Disclosure
      className="border-t border-separator py-2"
      summary={
        <span className="inline-flex flex-wrap items-baseline gap-x-4">
          <span>
            {proposal.target} · <span className="num">{kw(proposal.limit_kw)}</span>
          </span>
          <span className="font-normal text-text-2">
            {thermal
              ? t.telemetry.constraintOn(proposal.asset)
              : constraint.voltage_node
                ? t.telemetry.voltageAt(constraint.voltage_node)
                : t.telemetry.voltageUnrecorded}
          </span>
          <span className="text-callout font-normal text-text-2">
            <Time at={proposal.at} />
          </span>
        </span>
      }
    >
      <div className="grid gap-4 pt-1 pb-2">
        <h3 className="text-title3 font-semibold">{t.causes[proposal.cause]}</h3>
        <Facts
          rows={[
            [
              thermal ? t.evidence.estimatedLoad : t.evidence.estimatedVoltage,
              <span key="estimate" className="num">
                {value(constraint.estimate)}
              </span>,
            ],
            [
              t.evidence.threshold,
              <span key="threshold" className="num">
                {value(constraint.threshold)}
              </span>,
            ],
            [t.telemetry.estimateQuality, t.telemetry.estimates[constraint.quality]],
            [
              t.evidence.floor,
              <span key="floor" className="num">
                {kw(proposal.floor_kw)}
              </span>,
            ],
            [t.telemetry.expires, <Time key="until" at={proposal.valid_until} />],
          ]}
        />
        <section className="grid gap-2">
          <h4 className="text-headline">{t.telemetry.inputs}</h4>
          {inputs.length > 0 ? (
            <ul className="grid gap-2">
              {inputs.map((input) => (
                <li
                  key={JSON.stringify([input.source, input.kind, input.target, input.measured_at])}
                  className="grid gap-x-4 border-t border-separator pt-2 sm:grid-cols-[minmax(0,1fr)_auto]"
                >
                  <div>
                    <strong className="font-semibold">{input.target}</strong>
                    <span className="block text-callout text-text-2">
                      {[
                        t.telemetry.pointName[input.kind],
                        input.source,
                        input.ca !== null && input.ioa !== null && t.telemetry.address(input.ca, input.ioa),
                      ]
                        .filter(Boolean)
                        .join(" · ")}
                    </span>
                    <span className="block text-callout text-text-2">
                      {t.telemetry.measured} <Time at={input.measured_at} /> · {t.telemetry.arrived}{" "}
                      {input.arrived_at ? <Time at={input.arrived_at} /> : t.states.unavailable}
                    </span>
                  </div>
                  <strong className="num font-semibold">
                    {input.value === null ? t.telemetry.valueUnavailable : reading(input.value, input.unit)}
                  </strong>
                </li>
              ))}
            </ul>
          ) : (
            <p className="text-text-2">{t.telemetry.noInputs}</p>
          )}
          {proposal.input_count > inputs.length && (
            <Partial>
              {t.telemetry.partialInputs(number(inputs.length), number(proposal.input_count))}
            </Partial>
          )}
          <p className="text-callout text-text-2">{t.telemetry.record(proposal.evidence_seq)}</p>
        </section>
      </div>
    </Disclosure>
  );
}

function Proposals({ snapshot }: { snapshot: Snapshot }) {
  const shown = snapshot.proposals.length;
  return (
    <Panel aria-labelledby="proposal-title">
      <Head
        id="proposal-title"
        title={t.telemetry.proposals}
        focusable
        note={
          <>
            {t.telemetry.lastTick} · <Time at={snapshot.last_tick_at} />
          </>
        }
      />
      {shown ? (
        <>
          <ol>
            {snapshot.proposals
              .slice()
              .reverse()
              .map((proposal) => (
                <li key={proposal.evidence_seq}>
                  <Proposal proposal={proposal} />
                </li>
              ))}
          </ol>
          {snapshot.proposal_count > shown && (
            <Partial>{t.telemetry.latest(number(shown), number(snapshot.proposal_count))}</Partial>
          )}
        </>
      ) : (
        <Empty title={t.telemetry.noProposals} />
      )}
    </Panel>
  );
}

function Msb({ msb }: { msb: NonNullable<Snapshot["msb"]> }) {
  const words = t.telemetry;
  const { last_issue_seconds: issue } = msb;
  return (
    <span className="inline-flex flex-wrap items-center gap-x-3 gap-y-1">
      <span className="font-semibold">{new URL(msb.destination).host}</span>
      <span className="num text-text-2">
        {[
          words.sent(number(msb.sent)),
          words.accepted(number(msb.accepted)),
          words.confirmed(number(msb.confirmed)),
        ].join(" · ")}
        {issue != null && ` · ${words.lastIssue(seconds(issue, 0), seconds(ISSUE_SECONDS))}`}
      </span>
      {msb.refused > 0 && <Status tone="critical">{words.refused(number(msb.refused))}</Status>}
      {msb.withheld > 0 && <Status tone="critical">{words.withheld(number(msb.withheld))}</Status>}
      {msb.unresolved > 0 && <Status tone="critical">{words.unresolved(number(msb.unresolved))}</Status>}
    </span>
  );
}

/** Which node of the group this desk shows, who leads, and how many more may fail. */
function Group({ group }: { group: NonNullable<Snapshot["cluster"]> }) {
  const words = t.telemetry;
  const { node, members, leader, spare } = group;
  const leads = leader === node;
  return (
    <span className="inline-flex flex-wrap items-center gap-x-3 gap-y-1">
      <span className="num">
        {[
          words.node(number(node), number(members)),
          leader !== null && (leads ? words.leading : words.ledBy(number(leader))),
          leads && !!spare && words.spare(number(spare)),
        ]
          .filter(Boolean)
          .join(" · ")}
      </span>
      {leader === null && (
        <>
          <Status tone="critical">{words.noMajority}</Status>
          <span>{words.idle}</span>
        </>
      )}
      {leads && spare === 0 && <Status tone="critical">{words.noSpare}</Status>}
    </span>
  );
}

function Connection({ snapshot, feed, toggle }: { snapshot: Snapshot; feed: Feed; toggle: () => void }) {
  const refused = snapshot.transport.includes("refused");
  return (
    <Panel>
      <div className="mb-3 flex flex-wrap items-start justify-between gap-3">
        <p role="status" className="telemetry-state flex flex-wrap items-center gap-2">
          {feed === "paused" && <Status tone="info">{t.telemetry.paused}</Status>}
          {feed !== "lost" && (
            <>
              <State feed={feed} tone={CONNECTION[snapshot.connection]}>
                {t.telemetry.connection[snapshot.connection]}
              </State>
              <State feed={feed} tone={CAPTURE[snapshot.capture]}>
                {t.telemetry.capture[snapshot.capture]}
              </State>
            </>
          )}
        </p>
        {snapshot.capture === "recording" && (
          <Button onClick={toggle}>{feed === "paused" ? t.telemetry.resume : t.telemetry.pause}</Button>
        )}
      </div>
      <Facts
        rows={[
          [
            t.telemetry.transport,
            refused ? (
              <Notice key="transport" tone="critical">
                <Said>{snapshot.transport}</Said>
              </Notice>
            ) : (
              <Said key="transport">{snapshot.transport}</Said>
            ),
          ],
          snapshot.cluster && [
            t.telemetry.group,
            feed === "lost" ? t.telemetry.unknown : <Group key="group" group={snapshot.cluster} />,
          ],
          (feed === "lost" || !snapshot.alarms.length) && [
            t.telemetry.alarms,
            feed === "lost" ? t.telemetry.unknown : t.telemetry.noAlarms,
          ],
          [t.telemetry.msb, snapshot.msb ? <Msb key="msb" msb={snapshot.msb} /> : t.telemetry.nothingSent],
        ]}
      />
      {snapshot.diagnostic && (
        <div className="mt-3">
          <Notice tone="critical">
            <Said>{snapshot.diagnostic}</Said>
          </Notice>
        </div>
      )}
    </Panel>
  );
}

/** What the decision core reports and has not withdrawn. An alarm asks for a look; it limits nobody. */
function Alarms({ alarms }: { alarms: Snapshot["alarms"] }) {
  return (
    <Panel aria-labelledby="alarm-title">
      <Head id="alarm-title" title={t.telemetry.alarms} />
      <ul>
        {alarms.map((alarm) => (
          <li
            key={`${alarm.title}/${alarm.subject}`}
            className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1 border-t border-separator py-2"
          >
            <div className="min-w-0">
              <strong className="font-semibold">
                <Title>{alarm.title}</Title>
              </strong>{" "}
              · {alarm.subject}
              <span className="block text-callout text-text-2">
                {t.telemetry.alarmSince} <Time at={alarm.since} /> · {t.telemetry.record(alarm.evidence_seq)}
              </span>
            </div>
            <Outcome outcome={alarm.outcome} />
          </li>
        ))}
      </ul>
    </Panel>
  );
}

export function Telemetry({ url }: { url: URL }) {
  const { data, problem, feed, toggle } = useTelemetry();
  return (
    <Shell
      area="telemetry"
      areas={["telemetry"]}
      title={data?.feeder ?? t.telemetry.title}
      place={t.areas.telemetry}
      scope={data?.feeder}
      band={
        <>
          <span className="font-semibold text-text">{t.telemetry.shadow}</span>
          {data && (
            <span>
              {t.telemetry.snapshot} · <Time at={data.updated_at} />
            </span>
          )}
        </>
      }
    >
      <div className="grid gap-4 px-4 py-4 md:px-(--page-gutter)">
        {feed === "lost" && (
          <Failure what={t.telemetry.feedLost} problem={problem}>
            <p>{t.telemetry.retrying}</p>
          </Failure>
        )}
        {data ? (
          <>
            <Connection snapshot={data} feed={feed} toggle={toggle} />
            {feed !== "lost" && data.alarms.length > 0 && <Alarms alarms={data.alarms} />}
            <Trends url={url} feeder={data.feeder} head={data.head} digest={null} liveAt={data.updated_at} />
            <Points snapshot={data} url={url} feed={feed} />
            <Proposals snapshot={data} />
            <Panel className="py-2.5">
              <Disclosure summary={t.telemetry.head}>
                <div className="telemetry-head grid justify-items-start gap-2">
                  <p className="wrap-anywhere select-all">{data.head}</p>
                  <Copy
                    key={data.head}
                    text={() => data.head}
                    done={t.telemetry.headCopied}
                    fallback={t.telemetry.selectHead}
                  >
                    {t.telemetry.copyHead}
                  </Copy>
                </div>
              </Disclosure>
            </Panel>
          </>
        ) : (
          !problem && <Loading rows={8} />
        )}
      </div>
    </Shell>
  );
}
