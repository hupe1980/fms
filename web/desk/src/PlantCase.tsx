// One controllability check: what was asked, what the plant's own meter showed, and who judged
// it. A receipt sits in the control lane; only meter readings make the physical response.
import type { PointerEvent } from "react";
import { clock, instant, kw, number } from "./format";
import { Link, setParams, whole } from "./navigation";
import { caseAddress } from "./PlantDirectory";
import type { Schema } from "./read";
import { Button, Copy, Disclosure, Facts, FIELD, Head, Onward, Panel, Said, Status, Time } from "./ui";
import { t } from "./words";

type Review = Schema["PlantCheckReview"];
type Entry = {
  id: string;
  at: string;
  label: string;
  lane: "meter" | "control" | "retrieval";
  detail: string;
  /** The plant's own meter only: absent for any other source or boundary, null for a gap. */
  kw?: number | null;
};

function records(review: Review): Entry[] {
  const { plant, readings, instruction, retrieval } = review.evidence;
  const words = t.plants.record;
  const events: Entry[] = readings.map((r) => {
    const commissioned =
      plant.boundary_kind === "individual_plant" &&
      r.source === plant.meter_source &&
      r.boundary === plant.boundary;
    return {
      id: r.id,
      at: r.at,
      lane: "meter",
      label:
        r.id === review.baseline_id
          ? words.baseline
          : review.assessment_ids.includes(r.id)
            ? words.assessment
            : words.context,
      kw: commissioned ? r.injection_kw : undefined,
      detail: `${r.injection_kw === null ? t.states.unavailable : kw(r.injection_kw)} · ${r.source} · ${r.boundary}`,
    };
  });
  events.push({
    id: instruction.id,
    at: instruction.dispatched_at,
    lane: "control",
    label: words.sent,
    detail: `${words.sentDetail(kw(instruction.target_kw))} · ${instruction.plant_id} · ${instruction.control_path}`,
  });
  if (instruction.acknowledged_at && instruction.acknowledgement_id)
    events.push({
      id: instruction.acknowledgement_id,
      at: instruction.acknowledged_at,
      lane: "control",
      label: words.acknowledged,
      detail: instruction.control_path,
    });
  events.push({
    id: retrieval.id,
    at: retrieval.requested_at,
    lane: "retrieval",
    label: words.requested,
    detail: words.requestDetail,
  });
  if (retrieval.reply)
    events.push({
      id: retrieval.reply.id,
      at: retrieval.reply.at,
      lane: "retrieval",
      label: words.reply,
      detail: words.replyDetail(retrieval.reply.reading_id),
    });
  return events.sort((a, b) => Date.parse(a.at) - Date.parse(b.at));
}

const MARK = {
  reading: <circle className="trend-dot" cx="7" cy="7" r="4" />,
  requested: <line className="plant-request-line" x2="14" y1="7" y2="7" />,
  window: <rect className="plant-window" width="14" height="14" />,
  gap: <line className="trend-gap" x1="7" x2="7" y2="14" />,
};
const LANE = { control: 25, retrieval: 75 };

function Trace({ review, record: wanted }: { review: Review; record: number }) {
  const { plant, instruction } = review.evidence;
  const events = records(review);
  const first = events.findIndex((r) => r.id === review.assessment_ids[0]);
  const selected = wanted > 0 && wanted <= events.length ? wanted - 1 : Math.max(0, first);
  const select = (index: number) => setParams({ record: String(index + 1) });
  const record = events[selected];
  const times = events.map((r) => Date.parse(r.at));
  const start = Math.min(Date.parse(instruction.baseline_from), ...times);
  const end = Math.max(Date.parse(instruction.ends_at), ...times);
  const x = (at: string) => `${3 + (94 * (Date.parse(at) - start)) / (end - start)}%`;
  const values = events.flatMap((r) => (typeof r.kw === "number" ? [r.kw] : []));
  const high = Math.max(0, instruction.target_kw + instruction.tolerance_kw, ...values);
  const low = Math.min(0, instruction.target_kw - instruction.tolerance_kw, ...values);
  const y = (value: number) => `${86 - (72 * (value - low)) / (high - low || 1)}%`;
  const baseline = events.find((r) => r.id === review.baseline_id);
  const assessment = events.flatMap((r) =>
    review.assessment_ids.includes(r.id) && typeof r.kw === "number" ? [r.kw] : [],
  );
  const minimum = Math.min(...assessment);
  const maximum = Math.max(...assessment);
  const before = typeof baseline?.kw === "number" ? kw(baseline.kw) : t.states.unavailable;
  const during = !assessment.length
    ? t.states.unavailable
    : minimum === maximum
      ? kw(minimum)
      : t.plants.between(number(minimum), kw(maximum));
  const choose = (e: PointerEvent<SVGSVGElement>) => {
    const index = e.target instanceof SVGElement && e.target.getAttribute("data-record");
    if (index) select(whole(index));
  };
  const cursor = <line className="plant-cursor" x1={x(record.at)} x2={x(record.at)} y1="0" y2="100%" />;
  const gaps = events.some((r) => r.kw === null);
  return (
    <Panel aria-labelledby="plant-trace">
      <Head id="plant-trace" title={t.plants.trace} note={`${plant.boundary} · ${plant.meter_source}`} />
      <dl className="mb-4 flex flex-wrap gap-x-8 gap-y-2">
        {[
          [t.plants.before, before],
          [t.plants.window, during],
        ].map(([label, value]) => (
          <div key={label}>
            <dt className="text-callout text-text-2">{label}</dt>
            <dd className="num text-title1 font-semibold">{value}</dd>
          </div>
        ))}
      </dl>
      <figure aria-label={t.plants.figureSummary(before, during)}>
        <p className="mb-1 text-caption text-text-2">{t.plants.axis}</p>
        <div
          aria-hidden="true"
          className="grid grid-cols-[4rem_minmax(0,1fr)] gap-x-2 text-caption text-text-2"
        >
          <div className="num relative text-right">
            {[...new Set([high, 0, low])].map((value) => (
              <span key={value} className="absolute right-0 -translate-y-1/2" style={{ top: y(value) }}>
                {number(value)}
              </span>
            ))}
          </div>
          <div className="plant-plot h-52 border-l border-separator">
            <svg aria-hidden="true" className="plot" onPointerDown={choose}>
              <rect
                className="plant-window"
                x={x(instruction.assess_from)}
                width={`${(94 * (Date.parse(instruction.ends_at) - Date.parse(instruction.assess_from))) / (end - start)}%`}
                y="0"
                height="100%"
              />
              <line className="trend-zero" x1="0" x2="100%" y1={y(0)} y2={y(0)} />
              <line
                className="plant-request-line"
                x1={x(instruction.dispatched_at)}
                x2={x(instruction.ends_at)}
                y1={y(instruction.target_kw)}
                y2={y(instruction.target_kw)}
              />
              {cursor}
              {events.map((r, i) =>
                r.kw === undefined ? null : r.kw === null ? (
                  <line
                    key={r.id}
                    data-record={i}
                    className="trend-gap"
                    x1={x(r.at)}
                    x2={x(r.at)}
                    y1="5%"
                    y2="95%"
                  />
                ) : (
                  <circle
                    key={r.id}
                    data-record={i}
                    className={selected === i ? "plant-selected" : "trend-dot"}
                    cx={x(r.at)}
                    cy={y(r.kw)}
                    r={selected === i ? 6 : 4}
                  />
                ),
              )}
            </svg>
          </div>
          <div className="grid h-14 grid-rows-2 items-center text-right">
            <span>{t.plants.lanes.control}</span>
            <span>{t.plants.lanes.retrieval}</span>
          </div>
          <div className="h-14 border-t border-l border-separator">
            <svg aria-hidden="true" className="plot" onPointerDown={choose}>
              {Object.values(LANE).map((at) => (
                <line key={at} className="trend-grid" x1="0" x2="100%" y1={`${at}%`} y2={`${at}%`} />
              ))}
              {cursor}
              {events.map((r, i) =>
                r.lane === "meter" ? null : (
                  <circle
                    key={r.label}
                    data-record={i}
                    className={selected === i ? "plant-selected" : "plant-event"}
                    cx={x(r.at)}
                    cy={`${LANE[r.lane]}%`}
                    r={selected === i ? 6 : 4}
                  />
                ),
              )}
            </svg>
          </div>
          <div className="num col-start-2 flex justify-between gap-4 pt-1">
            <span>{clock(start)}</span>
            <span>{instant(end)}</span>
          </div>
        </div>
        <figcaption className="mt-2 flex flex-wrap gap-x-4 gap-y-1 text-callout text-text-2">
          {(["reading", "requested", "window", "gap"] as const)
            .filter((kind) => kind !== "gap" || gaps)
            .map((kind) => (
              <span key={kind} className="inline-flex items-center gap-1.5">
                <svg width="14" height="14" aria-hidden="true">
                  {MARK[kind]}
                </svg>
                {t.plants.legend[kind]}
              </span>
            ))}
        </figcaption>
      </figure>
      <div className="mt-4 grid gap-x-6 gap-y-2 border-t border-separator pt-4 sm:grid-cols-[repeat(auto-fit,minmax(20rem,1fr))] sm:items-end">
        <div className="min-w-0">
          <label htmlFor="plant-record" className="mb-1 block text-callout text-text-2">
            {t.plants.inspect}
          </label>
          <div className="flex min-w-0 gap-1.5">
            <Button
              icon="back"
              aria-label={t.plants.previousRecord}
              disabled={selected === 0}
              onClick={() => select(selected - 1)}
            />
            <select
              id="plant-record"
              className={`${FIELD} flex-1`}
              value={selected}
              onChange={(e) => select(whole(e.currentTarget.value))}
            >
              {events.map((r, i) => (
                <option key={`${r.id}-${r.label}`} value={i}>
                  {clock(r.at)} · {r.label}
                </option>
              ))}
            </select>
            <Button
              icon="chevron"
              aria-label={t.plants.nextRecord}
              disabled={selected === events.length - 1}
              onClick={() => select(selected + 1)}
            />
          </div>
        </div>
        <div aria-live="polite" className="min-w-0 wrap-anywhere">
          <strong className="font-semibold">{record.detail}</strong>
          <span className="block text-callout text-text-2">
            {record.id} · <Time at={record.at} />
          </span>
        </div>
      </div>
      <Disclosure className="mt-3" summary={t.plants.allRecords(number(events.length))}>
        <ol className="timeline">
          {events.map((r) => (
            <li key={`${r.id}-${r.label}`}>
              <div className="flex flex-wrap justify-between gap-x-4">
                <strong className="font-semibold">{r.label}</strong>
                <span className="text-callout text-text-2">
                  <Time at={r.at} />
                </span>
              </div>
              {r.detail}
              <span className="block text-callout text-text-2">{r.id}</span>
            </li>
          ))}
        </ol>
      </Disclosure>
    </Panel>
  );
}

export function PlantCase({
  review,
  demo,
  demos,
  attemptCount = 0,
  record,
  context,
}: {
  review: Review;
  demo?: string;
  demos: string[];
  attemptCount?: number;
  /** The timeline record in the address, counted from one; zero for the default. */
  record: number;
  context: URL;
}) {
  const { plant, instruction, retrieval, determination, profile, id, readings, purpose, work_order } =
    review.evidence;
  const words = t.plants;
  const returned = readings.find((r) => r.id === retrieval.reply?.reading_id);
  const retrieved = review.retrieval_status === "retrieved";
  const charging = plant.kind === "storage" && instruction.target_kw < 0;
  const tone = (outcome: Review["response"]) => (outcome === "measured_response" ? "done" : "critical");
  const link = () =>
    new URL(
      caseAddress(plant.id, { demo, attempt: demo ? undefined : id, digest: review.input_sha256 }),
      window.location.origin,
    ).href;
  const labels = words.facts;
  return (
    <div className="grid gap-4">
      <header className="plant-mast flex flex-wrap items-start justify-between gap-x-6 gap-y-3">
        <div className="min-w-0">
          <h2 className="text-title1 font-semibold">{plant.name}</h2>
          <p className="text-text-2">
            {words.check} · {words.purpose[purpose]} · {words.kindLong[plant.kind]} · {plant.id} ·{" "}
            <Time at={instruction.dispatched_at} />
          </p>
          {!demo && (
            <p className="text-callout wrap-anywhere text-text-2">
              {words.attempt(id)}
              {work_order && ` · ${words.workOrder(work_order)}`}
            </p>
          )}
        </div>
        <div className="no-print flex flex-wrap items-center gap-x-4 gap-y-2">
          {attemptCount > 1 && (
            <Onward href={caseAddress(plant.id, { history: true, context })} state={{ attemptReturn: id }}>
              {words.allAttempts(number(attemptCount))}
            </Onward>
          )}
          <Copy text={link} done={words.copied}>
            {words.copy}
          </Copy>
        </div>
      </header>
      {demos.length > 1 && (
        <fieldset className="no-print flex flex-wrap items-center gap-x-2 gap-y-1">
          <legend className="float-left mr-2 text-callout text-text-2">{words.compare}</legend>
          {demos.map((slug) => (
            <Link
              key={slug}
              href={caseAddress(plant.id, { demo: slug, context })}
              aria-current={slug === demo ? "page" : undefined}
              className="inline-flex min-h-7 items-center rounded-control px-2.5 text-callout text-text no-underline hover:bg-fill aria-[current]:bg-fill-strong aria-[current]:font-semibold"
            >
              {words.demos[slug as keyof typeof words.demos]}
            </Link>
          ))}
        </fieldset>
      )}
      <Panel>
        <dl className="plant-summary grid gap-4 sm:grid-cols-3">
          <div className="plant-result">
            <dt className="mb-1 text-callout text-text-2">{words.physical}</dt>
            <dd>
              <Status tone={tone(review.response)}>{words.outcome[review.response]}</Status>
            </dd>
          </div>
          <div>
            <dt className="mb-1 text-callout text-text-2">{charging ? words.charging : words.requested}</dt>
            <dd className="num text-title2 font-semibold">{kw(instruction.target_kw)}</dd>
            <dd className="num text-callout text-text-2">{words.tolerance(kw(instruction.tolerance_kw))}</dd>
          </div>
          <div>
            <dt className="mb-1 text-callout text-text-2">{words.retrieval}</dt>
            <dd>
              <Status tone={retrieved ? "done" : "critical"}>
                {retrieved ? words.retrieved : words.notRetrieved}
              </Status>
            </dd>
          </div>
        </dl>
      </Panel>
      <div className="grid items-start gap-4 xl:grid-cols-[minmax(0,1.7fr)_minmax(0,1fr)]">
        <Trace review={review} record={record} />
        <aside aria-label={words.evidence} className="grid gap-4">
          <Panel aria-labelledby="plant-basis">
            <Head id="plant-basis" title={words.findings} />
            <ul className="grid list-disc gap-1.5 pl-4">
              {review.findings.map((finding) => (
                <li key={finding}>
                  <Said>{finding}</Said>
                </li>
              ))}
            </ul>
          </Panel>
          <Panel aria-labelledby="plant-determination">
            <Head id="plant-determination" title={words.determination} />
            {determination ? (
              <>
                <Status tone={tone(determination.outcome)}>{words.outcome[determination.outcome]}</Status>
                <p className="my-1">{determination.reason}</p>
                <p className="text-callout text-text-2">
                  {determination.reviewer} · <Time at={determination.at} />
                </p>
              </>
            ) : (
              <p className="text-text-2">{words.noDetermination}</p>
            )}
          </Panel>
          <Panel aria-labelledby="plant-retrieval">
            <Head id="plant-retrieval" title={words.retrieval} />
            <p className="mb-3">
              {retrieved && returned && returned.injection_kw !== null ? (
                <strong className="num text-title3 font-semibold">{kw(returned.injection_kw)}</strong>
              ) : (
                words.noValue
              )}
            </p>
            <Facts
              rows={[
                [
                  words.request,
                  <span key="request">
                    {retrieval.id}
                    <span className="block text-callout text-text-2">
                      <Time at={retrieval.requested_at} />
                    </span>
                  </span>,
                ],
                [
                  words.reply,
                  retrieval.reply ? (
                    <span key="reply">
                      {retrieval.reply.id}
                      <span className="block text-callout text-text-2">
                        <Time at={retrieval.reply.at} /> · {retrieval.reply.reading_id}
                      </span>
                    </span>
                  ) : (
                    words.noReply
                  ),
                ],
              ]}
            />
          </Panel>
        </aside>
      </div>
      <Panel className="py-2.5">
        <Disclosure className="plant-scope" summary={words.scope}>
          <Facts
            rows={[
              [labels.case, id],
              [labels.purpose, words.purpose[purpose]],
              [labels.profile, profile],
              [labels.origin, words.synthetic],
              [labels.controlPath, plant.control_path],
              [labels.instructed, instruction.plant_id],
              [labels.instructionPath, instruction.control_path],
              [labels.meter, plant.meter_source],
              [labels.boundary, plant.boundary],
              [labels.boundaryKind, words.boundaryKinds[plant.boundary_kind]],
              [labels.baseline, <Time key="baseline" at={instruction.baseline_from} />],
              [labels.assessment, <Time key="assessment" at={instruction.assess_from} />],
              [labels.ends, <Time key="ends" at={instruction.ends_at} />],
              [labels.input, review.input_sha256],
            ]}
          />
        </Disclosure>
      </Panel>
    </div>
  );
}
