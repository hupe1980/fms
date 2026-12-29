// The evidence of one incident: the limit and its floor first, then the exchange with the MSB,
// the feeder's readings and the recorded timeline. An acknowledgement is shown as what it is,
// a reply; only a later measurement speaks for the equipment.
import { type ReactNode, useEffect, useRef, useState } from "react";
import { estimate, kw, number, percent, perUnit, quantity, seconds, reading as volts } from "./format";
import { address, deskHref, Link, nodeUrl, path, useLocation } from "./navigation";
import { type Schema, useRead } from "./read";
import {
  Copy,
  Disclosure,
  Empty,
  Facts,
  Failure,
  Figure,
  Head,
  Loading,
  Onward,
  Outcome,
  Pages,
  Panel,
  Said,
  Status,
  Time,
  Title,
  type Tone,
} from "./ui";
import { lang, t } from "./words";

const PAGE = 25;
/** BK6-22-300 Anlage 1 Ziff. 4.2: from the grid result to the first issue. */
const ISSUE_SECONDS = 300;

type Detail = Schema["IncidentDetail"];
type Stage = Detail["dispatch"][number]["stage"];
const STAGE_TONE: Partial<Record<Stage, Tone>> = {
  "reported-success": "done",
  "reported-failure": "critical",
  unresolved: "critical",
  withheld: "critical",
};
const stageWord = (stage: unknown) => t.evidence.stage[String(stage)] ?? t.evidence.receipt;
const operation = (release: unknown) => (release ? t.evidence.release : t.evidence.limit);

function recordLabel(
  r: Schema["Record"],
  incident: Schema["Incident"],
  shadow: boolean,
  development: boolean,
): ReactNode {
  const e = r.event;
  const words = t.records;
  const again = typeof e.attempt === "number" && e.attempt > 1;
  if (development && e.type === "command") return words.limitPrepared;
  if (development && e.type === "release") return words.releasePrepared;
  if (shadow && e.type === "command") return again ? words.retryProposed : words.limitProposed;
  if (shadow && e.type === "release") return words.releaseProposed;
  if (e.type === "development-feeder-tick") return words.transformer;
  if (e.type === "development-msb-receipt") return `${operation(e.release)} · ${stageWord(e.stage)}`;
  if (e.type === "dispatch")
    return `${operation(e.release)} · ${stageWord(e.stage)} · ${t.evidence.attempt(String(e.attempt))}`;
  if (e.type === "transition")
    return `${t.believed[String(e.from)] ?? e.from} → ${t.believed[String(e.to)] ?? e.to}`;
  if (e.type === "alarm" && e.alarm === "not-determinable")
    return words.notDeterminable(percent(e.share), percent(e.required));
  if (e.type === "alarm" && e.alarm === "determinable") return words.determinable(percent(e.share));
  if (e.type === "alarm" && e.alarm === "voltage-band")
    return words.voltageBand(
      String(e.phase),
      perUnit((e.estimate as { mean: number }).mean),
      typeof e.busbar === "number" ? perUnit(e.busbar) : null,
    );
  if (e.type === "command")
    return r.seq === incident.closed ? words.superseded : again ? words.retry : words.limit;
  return words.other[e.type] ?? <Said>{e.type}</Said>;
}

function SourceReadings({ rows }: { rows: Schema["SourceRow"][] }) {
  return (
    <dl className="grid gap-3">
      {rows.map(({ id, source, at, arrived_at, reading }) => (
        <div key={id}>
          <dt className="font-semibold">
            {reading.kind === "connection"
              ? t.evidence.premisesReading(reading.connection, kw(reading.total))
              : reading.kind === "asset"
                ? t.evidence.assetReading(reading.asset, kw(reading.total))
                : t.evidence.busbarReading(reading.phase, volts(reading.volts, "V"))}
          </dt>
          <dd className="text-callout text-text-2">
            {t.evidence.row(id, source)} · {t.evidence.measured} <Time at={at} /> · {t.evidence.received}{" "}
            <Time at={arrived_at} />
          </dd>
        </div>
      ))}
    </dl>
  );
}

/** The limit's derivation, read from its evidence record only when opened. */
function WhyThisLimit({ incident }: { incident: string }) {
  const [open, setOpen] = useState(false);
  const { data, problem, retry } = useRead<Schema["Explanation"]>(
    open ? `/api/v1/incidents/${encodeURIComponent(incident)}/explanation` : null,
  );
  return (
    <Disclosure summary={t.evidence.why} onToggle={(event) => setOpen(event.currentTarget.open)}>
      {open && !data && !problem && <Loading />}
      {problem && <Failure what={t.states.whyFailed} problem={problem} onRetry={retry} />}
      {data && (
        <div className="measure grid gap-2">
          <ol className="grid list-decimal gap-1.5 pl-4">
            {data[lang].map((sentence) => (
              <li key={sentence}>{sentence}</li>
            ))}
          </ol>
          <p className="text-callout text-text-2">
            {t.evidence.whySource(data.sequence !== null ? ` #${data.sequence}` : "")}
          </p>
        </div>
      )}
    </Disclosure>
  );
}

type Links = {
  page: (offset: number) => string;
  incident: (id: string) => string;
  record: (owner: string, offset: number, seq: number) => string;
};

/** What a commissioned MSB did with the order, and how long each step took. */
function Dispatch({ receipts, page }: { receipts: Detail["dispatch"]; page: Links["page"] }) {
  const limits = receipts.filter((r) => r.operation === "limit");
  const issue = limits.find((r) => r.issue_seconds !== null)?.issue_seconds;
  const answer = limits.find((r) => r.answer_seconds !== null)?.answer_seconds;
  return (
    <Panel aria-label={t.evidence.dispatch}>
      <Head title={t.evidence.dispatch} />
      <Facts
        rows={[
          issue != null && [
            t.evidence.firstIssue,
            <span key="issue" className="flex flex-wrap items-center gap-2">
              {t.evidence.firstIssueOf(seconds(issue), seconds(ISSUE_SECONDS))}
              {issue > ISSUE_SECONDS && <Status tone="critical">{t.evidence.late}</Status>}
            </span>,
          ],
          answer != null && [t.evidence.answer, seconds(answer)],
          [t.evidence.order, <span key="order">{receipts[0]?.order_reference}</span>],
        ]}
      />
      <ol className="mt-4 grid gap-2">
        {receipts.map((r) => (
          <li key={r.seq}>
            <Link href={`${page(r.offset)}#record-${r.seq}`}>
              {operation(r.operation === "release")} · {stageWord(r.stage)} ·{" "}
              {t.evidence.attempt(number(r.attempt))} · #{r.seq}
            </Link>{" "}
            <span className="text-callout text-text-2">
              <Time at={r.observed_at} />
            </span>
            {r.detail && (
              <p>
                <Said>{r.detail}</Said>
              </p>
            )}
          </li>
        ))}
      </ol>
    </Panel>
  );
}

/** The two-process rehearsal: prepared, checked, sent and answered, never a measured effect. */
function Exchange({ detail, page }: { detail: Detail; page: Links["page"] }) {
  const { command, development_receipts: receipts } = detail;
  const limit = receipts.find((r) => r.operation === "limit");
  return (
    <Panel aria-label={t.evidence.exchange}>
      <Head title={t.evidence.exchange} note={t.evidence.synthetic} />
      <div className="grid gap-3">
        <Facts
          rows={receipts.map((r) => [
            operation(r.operation === "release"),
            <div key={r.operation} className="grid gap-0.5">
              <Link href={`${page(r.offset)}#record-${r.seq}`}>
                {stageWord(r.stage)} · #{r.seq}
              </Link>
              <span className="text-callout text-text-2">
                {t.evidence.order} <span className="select-all">{r.order_reference}</span>
              </span>
              {r.unresolved_reason && (
                <p>
                  <Said>{r.unresolved_reason}</Said>
                </p>
              )}
            </div>,
          ])}
        />
        {limit?.issue_checked_at && command && (
          <Facts
            rows={[
              [
                command.cause === "operator" ? t.evidence.operatorDecision : t.evidence.gridResult,
                <Time key="decided" at={command.decided_at} />,
              ],
              [t.evidence.issueCheck, <Time key="checked" at={limit.issue_checked_at} />],
              limit.decision_age_seconds !== null && [
                t.evidence.age,
                t.evidence.ageOf(seconds(limit.decision_age_seconds), seconds(ISSUE_SECONDS)),
              ],
            ]}
          />
        )}
        {limit?.withheld_reason && (
          <p>
            <Said>{limit.withheld_reason}</Said>
          </p>
        )}
        {limit?.peer_certificate_sha256 && (
          <Disclosure summary={t.evidence.tls}>
            <p className="text-text-2">{t.evidence.leaf}</p>
            <p className="wrap-anywhere select-all">{limit.peer_certificate_sha256}</p>
          </Disclosure>
        )}
      </div>
    </Panel>
  );
}

type Tick = NonNullable<Detail["feeder_response"]>["ticks"][number];

function Reading({ tick }: { tick: Tick }) {
  const { total_kw: measured, rating_kw: rating } = tick;
  const over = measured !== null && measured > rating;
  return (
    <div className="grid content-start gap-1">
      <strong className="text-title2 font-semibold">
        {measured === null ? t.evidence.noReading : kw(measured)}
      </strong>
      {measured !== null && rating > 0 && (
        <div aria-hidden="true" className="relative h-1.5 overflow-hidden rounded-full bg-fill-strong">
          <div
            className={`h-full rounded-full ${over ? "bg-critical" : "bg-chart-1"}`}
            style={{ width: `${Math.min(100, Math.max(0, (50 * measured) / rating))}%` }}
          />
          <div className="absolute inset-y-0 left-1/2 w-px bg-text" />
        </div>
      )}
      <span className="text-callout text-text-2">{t.evidence.ratingOf(tick.asset, kw(rating))}</span>
      <span>
        <Status tone={over ? "critical" : undefined}>
          {measured === null
            ? t.evidence.effectUnknown
            : over
              ? t.evidence.aboveRating
              : t.evidence.withinRating}
        </Status>
      </span>
    </div>
  );
}

function Target({
  target,
  alone,
  incident,
  links,
}: {
  target: Tick["targets"][number];
  alone: boolean;
  incident: string;
  links: Links;
}) {
  const { connection, decision, resource, peer_receipt: receipt } = target;
  return (
    <div className="response-target grid justify-items-start gap-0.5">
      {!alone && (
        <span>
          {target.incident && target.incident !== incident ? (
            <Link href={links.incident(target.incident)}>{connection}</Link>
          ) : (
            <strong className="font-semibold">{connection}</strong>
          )}
          {resource && <span className="ml-2 text-callout text-text-2">{resource}</span>}
        </span>
      )}
      <span>
        {decision.kind === "limit"
          ? t.evidence.ceiling(kw(decision.kw))
          : decision.kind === "release"
            ? t.evidence.lifted
            : t.evidence.hold}
      </span>
      {!alone && target.floor_kw !== null && (
        <span className="text-callout text-text-2">{t.evidence.floorOf(kw(target.floor_kw))}</span>
      )}
      {receipt && (
        <Link href={links.record(receipt.incident, receipt.offset, receipt.seq)}>
          <Status tone={STAGE_TONE[receipt.stage]}>
            {stageWord(receipt.stage)} · #{receipt.seq}
          </Status>
        </Link>
      )}
      {receipt?.refusal_reason && (
        <span className="text-callout text-text-2">
          {t.evidence.msbReason} · <Said>{receipt.refusal_reason}</Said>
        </span>
      )}
    </div>
  );
}

/** Each tick pairs what the transformer measured with what was ordered and answered by then. */
function FeederResponse({
  response,
  incident,
  links,
}: {
  response: NonNullable<Detail["feeder_response"]>;
  incident: string;
  links: Links;
}) {
  return (
    <Panel aria-label={t.evidence.response}>
      <Head title={t.evidence.response} note={t.evidence.responseHelp} />
      <ol className="feeder-response grid gap-4">
        {response.ticks.map((tick) => (
          <li
            key={tick.seq}
            className="grid gap-x-6 gap-y-3 border-t border-separator pt-3 sm:grid-cols-[13rem_minmax(0,1fr)]"
          >
            <Reading tick={tick} />
            <div className="grid content-start gap-3">
              {tick.targets.map((target) => (
                <Target
                  key={target.connection}
                  target={target}
                  alone={tick.targets.length === 1}
                  incident={incident}
                  links={links}
                />
              ))}
              <span className="text-callout text-text-2">
                {tick.source} ·{" "}
                <Link href={links.record(response.incident ?? incident, tick.offset, tick.seq)}>
                  <Time at={tick.tick_at} /> · #{tick.seq}
                </Link>
              </span>
            </div>
          </li>
        ))}
      </ol>
    </Panel>
  );
}

function CommandEvidence({ detail, page }: { detail: Detail; page: Links["page"] }) {
  const { command: c, incident, source } = detail;
  if (!c) return null;
  const limit = detail.development_receipts.find((r) => r.operation === "limit");
  const shadow = Boolean(source.input_sha256);
  const voltage = c.constraint_kind === "voltage";
  const value = (v: number) => (c.unit === "kW" ? kw(v) : quantity(v, c.unit));
  const pin = { head: source.head, input: source.input_sha256 ?? "log" };
  return (
    <Panel aria-label={t.evidence.command}>
      <dl className="mb-4 flex flex-wrap gap-x-10 gap-y-3">
        <Figure
          label={
            shadow || limit?.stage === "withheld"
              ? t.evidence.proposed
              : limit || c.confirmation
                ? t.evidence.requested
                : t.evidence.recorded
          }
        >
          {kw(c.limit_kw)}
        </Figure>
        <Figure label={t.evidence.floor}>{kw(c.floor_kw)}</Figure>
      </dl>
      <div className="grid gap-4">
        <WhyThisLimit incident={incident.id} />
        <Facts
          rows={[
            [
              t.evidence.acknowledgement,
              c.confirmation ? (
                <Link key="ack" href={`${page(c.confirmation.offset)}#record-${c.confirmation.seq}`}>
                  <Time at={c.confirmation.at} /> · #{c.confirmation.seq}
                </Link>
              ) : shadow ? (
                t.evidence.offline
              ) : (
                t.evidence.noAcknowledgement
              ),
            ],
            !!c.assignment && [
              t.evidence.connection,
              source.has_feeder_model ? (
                <Link key="premises" href={path("/master-data", { premises: c.assignment.premises, ...pin })}>
                  {t.evidence.inspect(c.assignment.premises)}
                </Link>
              ) : (
                c.assignment.premises
              ),
            ],
            !!c.assignment && [t.evidence.target, `${c.target} · ${t.evidence.mode[c.assignment.mode]}`],
            !!c.assignment?.resource && [t.evidence.resource, c.assignment.resource],
            !!c.assignment && [t.evidence.units, c.assignment.units.map((u) => u.id).join(", ")],
            !!c.assignment && [
              t.evidence.calculation,
              <Said key="calculation">{c.assignment.calculation}</Said>,
            ],
            [
              t.evidence.trigger,
              `${t.causes[c.cause] ?? c.cause} · ${voltage ? t.evidence.voltage : c.asset}`,
            ],
            voltage && [
              t.evidence.voltageNode,
              c.voltage_node && source.has_feeder_model ? (
                <Link key="node" href={nodeUrl(c.voltage_node, source)}>
                  {t.evidence.locate(c.voltage_node)}
                </Link>
              ) : (
                (c.voltage_node ?? t.evidence.nodeUnrecorded)
              ),
            ],
            c.cause === "operator"
              ? [t.evidence.operatorRequest, kw(c.threshold)]
              : [
                  voltage ? t.evidence.estimatedVoltage : t.evidence.estimatedLoad,
                  t.evidence.estimate(estimate(c.estimate), estimate(c.sd), c.unit),
                ],
            c.cause !== "operator" && [t.evidence.threshold, value(c.threshold)],
            [t.evidence.ruleSet, c.rule_set],
            [
              t.evidence.validUntil,
              <span key="valid">
                <Time at={c.valid_until} />
                {c.expiry_inferred && ` · ${t.evidence.expiryInferred}`}
              </span>,
            ],
          ]}
        />
        {!!c.input_rows?.length && (
          <Disclosure summary={t.evidence.sources(number(c.input_rows.length))}>
            <SourceReadings rows={c.input_rows} />
          </Disclosure>
        )}
      </div>
    </Panel>
  );
}

export function Investigation({
  detail,
  q,
  offset,
  evidence,
  selected,
}: {
  detail: Detail;
  q: string;
  offset: number;
  evidence: number;
  selected: boolean;
}) {
  const { incident: i, records, source } = detail;
  const development = detail.development_receipts.some((r) => r.operation === "limit");
  const { hash } = useLocation();
  const heading = useRef<HTMLHeadingElement>(null);
  // Closing a record leaves the focus on its link; only another incident moves it to the heading.
  const opened = useRef<string>(undefined);
  useEffect(() => {
    if (!selected) return;
    const record = document.getElementById(hash.slice(1));
    if (record) record.focus();
    else if (opened.current !== i.id) heading.current?.focus({ preventScroll: true });
    opened.current = i.id;
  }, [selected, hash, i.id]);
  const links: Links = {
    page: (page) => address(i.id, q, offset, page, source),
    incident: (id) => address(id, q, offset, 0, source),
    record: (owner, page, seq) => `${address(owner, q, offset, page, source)}#record-${seq}`,
  };
  /** The link to hand over: pinned to this evidence, without the reader's own language. */
  function handover() {
    const url = new URL(deskHref(address(i.id, "", 0, evidence, source)), window.location.origin);
    url.searchParams.delete("lang");
    if (records.some((record) => hash === `#record-${record.seq}`)) url.hash = hash;
    return url.href;
  }
  return (
    <article className="grid max-w-4xl min-w-0 gap-4" aria-labelledby="incident-heading">
      <header className="grid gap-2">
        <div className="lg:hidden">
          <Onward back href={address(undefined, q, offset, 0, source)}>
            {t.incidents.register}
          </Onward>
        </div>
        <div className="flex flex-wrap items-start justify-between gap-x-6 gap-y-2">
          <div className="min-w-0">
            <h2 id="incident-heading" ref={heading} tabIndex={-1} className="text-title1 font-semibold">
              <Title>{i.title}</Title>
            </h2>
            <p className="incident-subject">{i.subject}</p>
          </div>
          <Copy text={handover} done={t.states.linkCopied}>
            {t.states.copyLink}
          </Copy>
        </div>
        <p className="flex flex-wrap items-center gap-x-3 gap-y-1 text-callout text-text-2">
          <Outcome outcome={i.outcome} />
          <span>
            {t.evidence.opened} <Time at={i.opened_at} />
          </span>
          <span>
            {i.closed !== null
              ? t.evidence.closedAt(i.closed)
              : ["Rejected observation", "Operator notice"].includes(i.title)
                ? t.evidence.point
                : t.evidence.notClosed}
          </span>
        </p>
      </header>
      <CommandEvidence detail={detail} page={links.page} />
      {detail.rejection && (
        <Panel aria-label={t.evidence.rejection}>
          <Head title={t.evidence.rejectionWhy} />
          <p className="mb-3">
            <Said>{detail.rejection.explanation}</Said>
          </p>
          {detail.rejection.row && <SourceReadings rows={[detail.rejection.row]} />}
        </Panel>
      )}
      {detail.development_receipts.length > 0 && <Exchange detail={detail} page={links.page} />}
      {detail.dispatch.length > 0 && <Dispatch receipts={detail.dispatch} page={links.page} />}
      {detail.feeder_response && (
        <FeederResponse response={detail.feeder_response} incident={i.id} links={links} />
      )}
      <Panel aria-labelledby="timeline-title">
        <Head id="timeline-title" title={t.evidence.timeline}>
          <Onward href={address(undefined, i.subject)} className="no-print">
            {t.evidence.findFor(i.subject)}
          </Onward>
        </Head>
        <ol className="timeline">
          {records.map((r) => {
            const open = hash === `#record-${r.seq}`;
            return (
              <li key={r.hash}>
                <div className="flex flex-wrap justify-between gap-x-4">
                  <strong className="font-semibold">
                    {recordLabel(r, i, Boolean(source.input_sha256), development)}
                  </strong>
                  <span className="num text-callout text-text-2">#{r.seq}</span>
                </div>
                <div className="flex flex-wrap items-baseline gap-x-4 text-callout text-text-2">
                  <Time at={r.at} />
                  <Link
                    id={`record-${r.seq}`}
                    aria-expanded={open}
                    href={links.page(evidence) + (open ? "" : `#record-${r.seq}`)}
                    className="py-1"
                  >
                    {t.evidence.original}
                  </Link>
                </div>
                {open && (
                  <pre className="mt-1 rounded-control bg-fill p-3 text-callout whitespace-pre-wrap wrap-anywhere">
                    {JSON.stringify(r, null, 2)}
                  </pre>
                )}
              </li>
            );
          })}
        </ol>
        {!records.length && <Empty title={t.states.none} />}
        <Pages
          label={t.evidence.pages}
          previous={evidence > 0 ? links.page(Math.max(0, evidence - PAGE)) : undefined}
          next={detail.next_offset !== null ? links.page(detail.next_offset) : undefined}
          words={[t.evidence.earlier, t.evidence.later]}
        />
      </Panel>
    </article>
  );
}
