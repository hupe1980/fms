// The directory of the desks an operator can open. It says where a feeder is served, never
// whether it is reachable or what state its grid is in; the desk that opens checks the feeder.
import { useEffect, useRef, useState } from "react";
import { Icon } from "./design/Icon";
import { number } from "./format";
import { Link, navigate, path, plainClick, whole } from "./navigation";
import { type Schema, useRead } from "./read";
import { feederAreas, Shell, useSource } from "./Shell";
import { Button, Empty, Failure, FIELD, Loading, Pages, Panel, SearchField, walk } from "./ui";
import { t } from "./words";

const PAGE = 25;
const address = (query: string, page = 1) =>
  path("/stations", { q: query, page: page > 1 ? String(page) : "" });

function Results({
  directory,
  query,
  page,
  language,
}: {
  directory: Schema["StationDirectory"];
  query: string;
  page: number;
  /** The language chosen here, carried to the desk that opens. */
  language?: string;
}) {
  const count = useRef<HTMLParagraphElement>(null);
  useEffect(() => {
    function restoreFocus() {
      const state = window.history.state;
      if (state?.stationReturn) {
        const row = Array.from(document.querySelectorAll<HTMLAnchorElement>("a[data-station]")).find(
          (link) =>
            link.dataset.station === state.stationReturn.station && link.href === state.stationReturn.href,
        );
        row?.focus();
      } else if (state?.stationPage === address(query, page)) {
        count.current?.focus();
      } else {
        return;
      }
      const { stationReturn, stationPage, ...rest } = state;
      window.history.replaceState(rest, "");
    }
    restoreFocus();
    window.addEventListener("pageshow", restoreFocus);
    return () => window.removeEventListener("pageshow", restoreFocus);
  }, [page, query]);
  const words = query.trim().toLowerCase().split(/\s+/);
  const matches = directory.stations.flatMap((station) =>
    station.feeders
      .filter((feeder) => {
        const text = [station.id, station.name, feeder.id, feeder.name].join(" ").toLowerCase();
        return words.every((word) => text.includes(word));
      })
      .map((feeder) => ({ station, feeder })),
  );
  if (!matches.length)
    return (
      <Empty title={t.stations.none}>
        <p>{t.stations.noneNext}</p>
        <Link href="/stations">{t.stations.clear}</Link>
      </Empty>
    );
  const pages = Math.ceil(matches.length / PAGE);
  const current = Math.min(page, pages);
  const start = (current - 1) * PAGE;
  const visible = matches.slice(start, start + PAGE);
  const groups = new Map<Schema["Station"], Schema["DeskEntry"][]>();
  for (const { station, feeder } of visible) {
    const group = groups.get(station);
    if (group) group.push(feeder);
    else groups.set(station, [feeder]);
  }
  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
        <p className="text-callout text-text-2" ref={count} role="status" tabIndex={-1}>
          {t.stations.showing(
            number(start + 1),
            number(start + visible.length),
            number(matches.length),
            matches.length === 1,
          )}
        </p>
        {pages > 1 && (
          <label className="flex items-center gap-2 text-callout text-text-2">
            {t.stations.page}
            <select
              aria-label={t.stations.pageLabel}
              className={FIELD}
              value={current}
              onChange={(e) => navigate(address(query, whole(e.currentTarget.value, 1)))}
            >
              {Array.from({ length: pages }, (_, n) => n + 1).map((n) => (
                <option key={n} value={n}>
                  {t.stations.pageOf(number(n), number(pages))}
                </option>
              ))}
            </select>
          </label>
        )}
      </div>
      {/* biome-ignore lint/a11y/noStaticElementInteractions: Arrow keys walk the links inside. */}
      <div onKeyDown={walk} className="grid gap-4">
        {Array.from(groups, ([station, rows]) => (
          <Panel className="overflow-hidden p-0" key={station.id}>
            <h2 className="flex flex-wrap items-baseline gap-x-3 px-4 pt-3 pb-2 text-title3 font-semibold">
              {station.name}
              <span className="text-callout font-normal text-text-2">{station.id}</span>
            </h2>
            <ul>
              {rows.map((feeder) => {
                const base = feeder.origin === "/" ? "" : feeder.origin;
                return (
                  <li key={feeder.id}>
                    <a
                      href={`${base}${path("/", { feeder: feeder.id, lang: language })}`}
                      className="flex items-center justify-between gap-4 border-t border-separator px-4 py-2.5 text-text no-underline hover:bg-fill hover:no-underline focus-visible:-outline-offset-3"
                      rel="noreferrer"
                      data-station={station.id}
                      onClick={(e) => {
                        if (plainClick(e))
                          window.history.replaceState(
                            {
                              ...window.history.state,
                              stationReturn: { station: station.id, href: e.currentTarget.href },
                            },
                            "",
                          );
                      }}
                      aria-label={t.stations.open(feeder.name, feeder.id, station.name, station.id)}
                    >
                      <span className="min-w-0">
                        <strong className="block font-semibold">{feeder.name}</strong>
                        <span className="text-callout text-text-2">{feeder.id}</span>
                      </span>
                      <span className="flex items-center gap-2 text-right text-callout text-text-2">
                        {base ? new URL(base).host : t.stations.here}
                        <Icon name={base ? "external" : "chevron"} className="shrink-0" />
                      </span>
                    </a>
                  </li>
                );
              })}
            </ul>
          </Panel>
        ))}
      </div>
      <Pages
        label={t.stations.pages}
        previous={current > 1 ? address(query, current - 1) : undefined}
        next={start + visible.length < matches.length ? address(query, current + 1) : undefined}
        words={[t.stations.previous, t.stations.next]}
        state={(href) => ({ stationPage: href })}
      />
    </>
  );
}

export function Stations({ url }: { url: URL }) {
  const source = useSource(true);
  const directory = useRead<Schema["StationDirectory"]>("/api/v1/stations");
  const query = url.searchParams.get("q") ?? "";
  const [term, setTerm] = useState(query);
  useEffect(() => setTerm(query), [query]);
  return (
    <Shell
      area="stations"
      areas={feederAreas(source, "stations")}
      title={t.areas.stations}
      band={t.stations.intro}
    >
      <div className="grid max-w-4xl gap-4 px-4 py-4 md:px-(--page-gutter)">
        <search>
          <form
            className="flex max-w-xl items-end gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              navigate(address(term.trim()));
            }}
          >
            <SearchField
              id="station-query"
              className="min-w-0 flex-1"
              label={t.stations.find}
              placeholder={t.stations.hint}
              value={term}
              onChange={(e) => setTerm(e.currentTarget.value)}
            />
            <Button type="submit">{t.states.search}</Button>
          </form>
        </search>
        {directory.problem ? (
          <Failure what={t.states.stationsFailed} problem={directory.problem} onRetry={directory.retry} />
        ) : directory.data ? (
          <Results
            directory={directory.data}
            query={query}
            page={whole(url.searchParams.get("page"), 1)}
            language={url.searchParams.get("lang") ?? undefined}
          />
        ) : (
          <Loading rows={8} />
        )}
      </div>
    </Shell>
  );
}
