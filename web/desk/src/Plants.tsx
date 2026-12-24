// Controllability reviews: the directory, one plant's attempts, and one case. A case link can pin
// the evidence it was made from; a service that holds anything else is not shown under that link.
import { useEffect, useRef, useState } from "react";
import { number } from "./format";
import { Link, path, whole } from "./navigation";
import { PlantCase } from "./PlantCase";
import {
  caseAddress,
  fleetAddress,
  NothingChosen,
  PlantChooser,
  PlantList,
  usePlants,
} from "./PlantDirectory";
import { type Read, type Schema, useRead, useTwoPanes } from "./read";
import { feederAreas, Shell, useSource } from "./Shell";
import { Failure, Head, Loading, Notice, Onward, Status, Time, walk } from "./ui";
import { t } from "./words";

type Review = Schema["PlantCheckReview"];
const demoCases = ["response", "no-response", "missing"];

/** What the address asks for, or that it cannot be trusted to name one case. */
function request(params: URLSearchParams) {
  const pins = params.getAll("sha256");
  const demos = params.getAll("demo");
  const plants = params.getAll("plant");
  const attempts = params.getAll("attempt");
  const histories = params.getAll("history");
  const [plant] = plants;
  const [demo] = demos;
  const [attempt] = attempts;
  const history = histories.length > 0;
  const invalid =
    demos.length > 1 ||
    (demos.length === 1 && !demoCases.includes(demo)) ||
    attempts.length > 1 ||
    (attempts.length === 1 && (!plant || !attempt.trim() || demos.length > 0)) ||
    (history &&
      (histories.length !== 1 ||
        histories[0] !== "1" ||
        !plant ||
        pins.length > 0 ||
        demos.length > 0 ||
        attempts.length > 0)) ||
    plants.length > 1 ||
    (plants.length === 1 && !plant.trim()) ||
    pins.length > 1 ||
    (pins.length === 1 && (!plant || (!attempt && !demo) || !/^[a-f0-9]{64}$/.test(pins[0])));
  return { plant, demo, attempt, history, invalid, pin: pins[0] as string | undefined };
}

function AttemptHistory({ plant, url }: { plant: string; url: URL }) {
  const result = useRead<Schema["PlantAttemptHistory"]>(
    `/api/v1/plant-attempts?${new URLSearchParams({ plant })}`,
  );
  const history = result.data;
  const rows = useRef<HTMLOListElement>(null);
  useEffect(() => {
    if (!history || history.plant.id !== plant) return;
    const { attemptReturn, ...state } = window.history.state ?? {};
    if (!attemptReturn) return;
    const row = Array.from(rows.current?.querySelectorAll("a") ?? []).find(
      (link) => link.dataset.attempt === attemptReturn,
    );
    if (row) {
      row.focus();
      window.history.replaceState(state, "");
    }
  }, [history, plant]);
  if (result.problem || (history && history.plant.id !== plant))
    return (
      <section>
        <Head title={t.plants.historyFailed} />
        <Failure what={t.plants.historyWhy(plant)} onRetry={result.retry} retry={t.plants.retryHistory} />
      </section>
    );
  if (!history) return <Loading rows={6} />;
  const count = history.attempts.length;
  return (
    <section aria-labelledby="history-title">
      <Head
        id="history-title"
        title={history.plant.name}
        note={`${t.plants.check} · ${t.plants.kindLong[history.plant.kind]} · ${plant}`}
      />
      <div className="mb-2 flex flex-wrap items-baseline justify-between gap-x-4">
        <h3 className="text-title3 font-semibold">{t.plants.recorded(number(count), count === 1)}</h3>
        <span className="text-callout text-text-2">{t.plants.newest}</span>
      </div>
      <ol
        ref={rows}
        aria-label={t.plants.recordedList}
        onKeyDown={walk}
        className="overflow-hidden rounded-panel border border-separator bg-surface"
      >
        {history.attempts.map((entry) => (
          <li key={entry.id} className="border-b border-separator last:border-0">
            <Link
              data-attempt={entry.id}
              href={caseAddress(plant, { attempt: entry.id, digest: entry.input_sha256, context: url })}
              leave={{ attemptReturn: entry.id }}
              className="flex flex-wrap items-start justify-between gap-x-6 gap-y-2 px-4 py-3 text-text no-underline hover:bg-fill hover:no-underline focus-visible:-outline-offset-3"
            >
              <span className="min-w-0">
                <strong className="block font-semibold">{t.plants.purpose[entry.purpose]}</strong>
                <span className="block text-callout text-text-2">
                  <Time at={entry.dispatched_at} />
                </span>
                <span className="block text-callout wrap-anywhere text-text-2">{entry.id}</span>
                {entry.work_order && (
                  <span className="block text-callout wrap-anywhere text-text-2">
                    {t.plants.workOrder(entry.work_order)}
                  </span>
                )}
              </span>
              <span className="grid justify-items-start gap-1">
                <Status tone={entry.response === "measured_response" ? "done" : "critical"}>
                  {t.plants.outcome[entry.response]}
                </Status>
                <span className="text-callout text-text-2">
                  {t.plants.retrievalOf(
                    entry.retrieval_status === "retrieved" ? t.plants.retrieved : t.plants.notRetrieved,
                  )}
                </span>
              </span>
            </Link>
          </li>
        ))}
      </ol>
    </section>
  );
}

function Withheld({ view }: { view: Read<Review> }) {
  const status = view.problem?.status;
  return (
    <section>
      <Head title={t.plants.unavailable} />
      <Failure
        what={status === 404 ? t.plants.missing : status === 409 ? t.plants.several : t.plants.unavailable}
        problem={status === 404 || status === 409 ? undefined : view.problem}
        onRetry={view.retry}
      />
    </section>
  );
}

export function Plants({ url }: { url: URL }) {
  const fleet = url.pathname === "/plants";
  const twoPanes = useTwoPanes();
  const asked = request(fleet ? new URLSearchParams() : url.searchParams);
  const view = useRead<Review>(
    fleet || asked.invalid || asked.history
      ? null
      : path("/api/v1/plant-check", { plant: asked.plant, demo: asked.demo, attempt: asked.attempt }),
  );
  const answered = new URLSearchParams(view.location?.split("?")[1]);
  const demo = answered.get("demo") ?? undefined;
  const plant = view.data?.evidence.plant.id;
  const attempt = answered.get("attempt");
  const status = view.problem?.status;
  const history =
    !asked.invalid &&
    asked.plant !== undefined &&
    (asked.history || (status === 409 && !asked.pin && !asked.attempt && !asked.demo));
  const mismatch =
    view.data !== undefined &&
    ((asked.plant !== undefined && plant !== asked.plant) ||
      answered.get("plant") !== plant ||
      (asked.demo !== undefined && asked.demo !== demo) ||
      (!demo && attempt !== view.data.evidence.id) ||
      (asked.attempt !== undefined && attempt !== asked.attempt) ||
      (asked.pin !== undefined && asked.pin !== view.data.input_sha256));
  const directory = usePlants(url, !asked.invalid && !mismatch);
  const [feeder, setFeeder] = useState<string>();
  const listed = directory.read.data;
  useEffect(() => {
    if (listed) setFeeder(listed.feeder);
  }, [listed]);
  const source = useSource(Boolean(feeder));
  const areas = source
    ? feederAreas(source, "plants")
    : feeder
      ? (["network", "plants"] as const)
      : (["plants"] as const);

  // Leaving a list for its detail on one pane removes the focused row: continue at the content.
  const place = `${url.pathname} ${asked.plant} ${asked.attempt} ${asked.demo}`;
  const seen = useRef(place);
  useEffect(() => {
    if (seen.current === place) return;
    seen.current = place;
    if (document.activeElement === document.body) document.getElementById("workspace")?.focus();
  }, [place]);

  if (asked.invalid || mismatch)
    return (
      <Shell areas={[]} title={asked.invalid ? t.plants.invalid : t.plants.changed} stopped>
        <div role="alert">
          <Notice tone="critical">{asked.invalid ? t.plants.invalidNext : t.plants.changedNext}</Notice>
        </div>
        <p>
          <Onward href="/plants">{t.plants.chooseOther}</Onward>
        </p>
      </Shell>
    );

  const returning = url.searchParams.get("from") === "plants" || history;
  const loading = !view.data && !view.problem;
  // Beside a pinned case the list waits until the pin is verified.
  const showList =
    fleet ||
    history ||
    view.data !== undefined ||
    (!asked.pin && (loading || status === 404)) ||
    (loading && returning);
  const list = {
    url,
    directory,
    current: history ? asked.plant : (plant ?? (twoPanes ? asked.plant : undefined)),
    demo,
  };
  const title = fleet ? t.areas.plants : history ? t.plants.history : t.plants.review;
  return (
    <Shell
      area="plants"
      areas={[...areas]}
      title={t.areas.plants}
      tab={title}
      scope={view.data ? `${view.data.evidence.plant.name} · ${view.data.evidence.id}` : undefined}
      band={<span className="font-semibold text-text">{t.plants.mode}</span>}
    >
      <div className={twoPanes && showList ? "grid grid-cols-[340px_minmax(0,1fr)]" : ""}>
        {showList &&
          (twoPanes || fleet ? (
            <PlantList {...list} />
          ) : returning ? (
            <p className="px-4 pt-3">
              <Onward back href={fleetAddress(url)} state={{ plantReturn: asked.plant }}>
                {t.plants.back}
              </Onward>
            </p>
          ) : (
            <PlantChooser {...list} />
          ))}
        {fleet ? (
          twoPanes && <NothingChosen />
        ) : (
          <div className="min-w-0 px-4 py-4 md:px-(--page-gutter)">
            {history ? (
              <AttemptHistory key={asked.plant} plant={asked.plant} url={url} />
            ) : view.problem ? (
              <Withheld view={view} />
            ) : view.data ? (
              <PlantCase
                key={view.data.input_sha256}
                review={view.data}
                demo={demo}
                demos={demoCases.filter((slug) => view.demos?.split(",").includes(slug))}
                attemptCount={view.attemptCount}
                record={whole(url.searchParams.get("record"))}
                context={url}
              />
            ) : (
              <Loading rows={8} />
            )}
          </div>
        )}
      </div>
    </Shell>
  );
}
