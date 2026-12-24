// The incident register beside the evidence of one incident. The selection lives in the address;
// on one pane the two take turns, and going back lands on the row that was open.
import { useCallback, useEffect, useRef, useState } from "react";
import { Coverage } from "./Coverage";
import { number } from "./format";
import { Investigation } from "./Investigation";
import { address, Link, navigate, sameFeederSnapshot, whole } from "./navigation";
import { type Schema, useRead, useTwoPanes } from "./read";
import {
  Button,
  Empty,
  Failure,
  Loading,
  Onward,
  Outcome,
  Pages,
  ROW,
  SearchField,
  Time,
  Title,
  walk,
} from "./ui";
import { lang, serviceTerm, shownTerm, t } from "./words";

const PAGE = 25;

function incidentId(path: string) {
  const segment = path.split("/")[2];
  if (!segment) return undefined;
  try {
    return decodeURIComponent(segment);
  } catch {
    return segment;
  }
}

/** The register and the selected incident, read together so they can be verified together. */
export function useIncidents(url: URL, shown: boolean) {
  const twoPanes = useTwoPanes();
  const q = url.searchParams.get("q") ?? "";
  const offset = whole(url.searchParams.get("offset"));
  const evidence = whole(url.searchParams.get("evidence"));
  const id = shown ? incidentId(url.pathname) : undefined;
  const list = useRead<Schema["IncidentPage"]>(
    shown ? `/api/v1/incidents?${new URLSearchParams({ q, offset: String(offset) })}` : null,
  );
  const current = shown ? (id ?? (twoPanes ? list.data?.items[0]?.id : undefined)) : undefined;
  const detail = useRead<Schema["IncidentDetail"]>(
    current ? `/api/v1/incidents/${encodeURIComponent(current)}?offset=${evidence}` : null,
  );
  const mixed =
    detail.data !== undefined &&
    (detail.data.incident.id !== current ||
      (list.data !== undefined && !sameFeederSnapshot(list.data.source, detail.data.source)));
  const back = useCallback(() => navigate(address(undefined, q, offset)), [q, offset]);
  return {
    q,
    offset,
    evidence,
    id,
    current,
    list,
    detail,
    mixed,
    source: list.data?.source ?? detail.data?.source,
    back: id ? back : undefined,
  };
}

function Register({ q, offset, id, current, list }: ReturnType<typeof useIncidents>) {
  const [term, setTerm] = useState(shownTerm(q));
  // biome-ignore lint/correctness/useExhaustiveDependencies: Coming back from an incident drops an unsent term, and a new language renames it.
  useEffect(() => setTerm(shownTerm(q)), [q, id, lang]);
  const items = list.data?.items ?? [];
  return (
    <section
      aria-labelledby="register-title"
      className={`no-print register border-separator lg:sticky lg:top-(--topbar) lg:h-[calc(100dvh-var(--topbar))] lg:overflow-y-auto lg:border-r ${id ? "max-lg:hidden" : ""}`}
    >
      <div className="grid gap-3 px-4 pt-4 pb-2">
        <h2 id="register-title" tabIndex={-1} className="text-title2 font-semibold">
          {t.incidents.register}
        </h2>
        <search>
          <form
            className="flex items-end gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              navigate(address(undefined, serviceTerm(term)));
            }}
          >
            <SearchField
              id="query"
              className="min-w-0 flex-1"
              label={t.incidents.search}
              placeholder={t.incidents.hint}
              value={term}
              onChange={(e) => setTerm(e.target.value)}
            />
            <Button type="submit">{t.states.search}</Button>
          </form>
        </search>
        {/* biome-ignore lint/a11y/useSemanticElements: These are links, not form fields. */}
        <div role="group" aria-label={t.incidents.filter} className="flex flex-wrap gap-1">
          {[
            ["", t.incidents.all],
            ["Power limit", t.incidents.limits],
            ["Failsafe", t.incidents.failsafe],
          ].map(([value, label]) => (
            <Link
              key={value}
              aria-current={q === value ? "true" : undefined}
              href={address(undefined, value)}
              className="inline-flex min-h-7 items-center rounded-full bg-fill px-3 text-callout text-text-2 no-underline hover:bg-fill-strong hover:no-underline aria-[current]:bg-accent aria-[current]:font-semibold aria-[current]:text-text-on-accent"
            >
              {label}
            </Link>
          ))}
        </div>
        {items.length > 0 && (
          <p role="status" className="text-callout text-text-2">
            {t.incidents.showing(number(offset + 1), number(offset + items.length))}
            {q && ` ${t.incidents.matching(shownTerm(q))}`}
          </p>
        )}
      </div>
      {list.problem && !id ? (
        <div className="px-4">
          <Failure what={t.states.registerFailed} problem={list.problem} onRetry={list.retry} />
        </div>
      ) : !list.data && !list.problem ? (
        <div className="px-4">
          <Loading rows={8} />
        </div>
      ) : null}
      <ul className="rows border-t border-separator" onKeyDown={walk}>
        {items.map((i) => (
          <li key={i.id}>
            <Link
              id={`row-${i.id}`}
              className={ROW}
              aria-current={current === i.id ? "true" : undefined}
              href={address(i.id, q, offset, 0, list.data?.source)}
            >
              <span className="flex items-start justify-between gap-2">
                <strong className="font-semibold">
                  <Title>{i.title}</Title>
                </strong>{" "}
                <Outcome outcome={i.outcome} />
              </span>{" "}
              <span className="mt-0.5 flex flex-wrap justify-between gap-x-2 text-callout text-text-2">
                <span>
                  {i.subject} · #{i.opened}
                </span>
                <Time at={i.opened_at} />
              </span>
            </Link>
          </li>
        ))}
      </ul>
      <div className="px-4">
        {list.data && !items.length && (
          <Empty title={offset ? t.incidents.emptyPage : q ? t.incidents.noMatch : t.incidents.empty}>
            {offset ? (
              <Link href={address(undefined, q)}>{t.incidents.firstPage}</Link>
            ) : (
              q && <Link href="/incidents">{t.incidents.clear}</Link>
            )}
          </Empty>
        )}
        <Pages
          label={t.incidents.pages}
          previous={offset > 0 ? address(undefined, q, Math.max(0, offset - PAGE)) : undefined}
          next={list.data?.next_offset != null ? address(undefined, q, list.data.next_offset) : undefined}
        />
      </div>
    </section>
  );
}

export function Incidents(view: ReturnType<typeof useIncidents>) {
  const { q, offset, evidence, id, current, list, detail, source } = view;
  const open = useRef<{ id: string; q: string; offset: number } | undefined>(undefined);
  useEffect(() => {
    if (id) {
      open.current = { id, q, offset };
    } else if (list.data && open.current) {
      const left = open.current;
      open.current = undefined;
      if (left.q === q && left.offset === offset)
        (document.getElementById(`row-${left.id}`) ?? document.getElementById("register-title"))?.focus();
    }
  }, [id, q, offset, list.data]);
  if (source?.commissioning_only)
    return (
      <div className="px-4 md:px-(--page-gutter)">
        <Empty title={t.incidents.modelOnly}>
          <p>{t.incidents.modelOnlyNext}</p>
          <Onward href="/">{t.incidents.inspectFeeder}</Onward>
        </Empty>
      </div>
    );
  return (
    <div className="lg:grid lg:grid-cols-[var(--pane-list)_minmax(0,1fr)]">
      <Register {...view} />
      <div className="grid min-w-0 content-start gap-4 px-4 py-4 md:px-(--page-gutter)">
        {source?.input_sha256 && (
          <Coverage
            key={`${source.input_sha256}/${source.head}`}
            digest={source.input_sha256}
            head={source.head}
          />
        )}
        {detail.data && list.data ? (
          <Investigation
            key={detail.data.incident.id}
            detail={detail.data}
            q={q}
            offset={offset}
            evidence={evidence}
            selected={!!id}
          />
        ) : detail.problem || (id && list.problem) ? (
          <Failure
            what={detail.problem ? t.states.incidentFailed : t.states.registerFailed}
            problem={detail.problem ?? list.problem}
            onRetry={detail.problem ? detail.retry : list.retry}
          >
            <Link href={address(undefined, q, offset)}>{t.incidents.register}</Link>
          </Failure>
        ) : current ? (
          <Loading rows={8} />
        ) : (
          list.data && items(list.data) && <p className="text-text-2 max-lg:hidden">{t.incidents.select}</p>
        )}
      </div>
    </div>
  );
}
const items = (page: Schema["IncidentPage"]) => page.items.length > 0;
