import { useEffect, useRef, useState } from "react";
import { DeskHeader } from "./DeskHeader";
import { Link, navigate } from "./navigation";
import { type Schema, useRead } from "./read";
import { useDeskTitle } from "./replay-navigation";

function address(query: string, page = 1) {
  const params = new URLSearchParams();
  if (query) params.set("q", query);
  if (page > 1) params.set("page", String(page));
  return `/stations${params.size ? `?${params}` : ""}`;
}

function Results({
  directory,
  query,
  page,
}: {
  directory: Schema["StationDirectory"];
  query: string;
  page: number;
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
      <section className="my-4 rounded-xl border border-line bg-white p-4 shadow-xs wrap-anywhere">
        <h2>No matching feeders</h2>
        <p>Try another station name or feeder ID.</p>
        <Link href="/stations">Clear search</Link>
      </section>
    );
  const pages = Math.ceil(matches.length / 25);
  const current = Math.min(page, pages);
  const start = (current - 1) * 25;
  const visible = matches.slice(start, start + 25);
  const groups = new Map<Schema["Station"], Schema["DeskEntry"][]>();
  for (const { station, feeder } of visible) {
    const group = groups.get(station);
    if (group) group.push(feeder);
    else groups.set(station, [feeder]);
  }
  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
        <p className="text-muted" ref={count} role="status" tabIndex={-1}>
          Showing {start + 1}–{start + visible.length} of {matches.length}{" "}
          {matches.length === 1 ? "feeder" : "feeders"}
        </p>
        {pages > 1 && (
          <label>
            Page{" "}
            <select
              aria-label="Station results page"
              value={current}
              onChange={(e) => navigate(address(query, Number(e.currentTarget.value)))}
            >
              {Array.from({ length: pages }, (_, n) => n + 1).map((number) => (
                <option key={number} value={number}>
                  {number} of {pages}
                </option>
              ))}
            </select>
          </label>
        )}
      </div>
      {Array.from(groups, ([station, rows]) => (
        <section
          className="my-4 overflow-hidden rounded-xl border border-line bg-white shadow-xs wrap-anywhere"
          key={station.id}
        >
          <header className="bg-wash px-4 py-3">
            <h2 className="text-xl">{station.name}</h2>
            <small className="block text-muted">{station.id}</small>
          </header>
          <ul className="m-0 list-none p-0">
            {rows.map((feeder) => {
              const base = feeder.origin === "/" ? "" : feeder.origin;
              return (
                <li key={feeder.id}>
                  <a
                    href={`${base}/?${new URLSearchParams({ feeder: feeder.id })}`}
                    className="flex items-center justify-between gap-4 border-0 border-t border-solid border-line px-4 py-3 no-underline hover:bg-wash focus-visible:-outline-offset-3"
                    rel="noreferrer"
                    data-station={station.id}
                    onClick={(e) => {
                      if (!e.button && !e.metaKey && !e.altKey && !e.ctrlKey && !e.shiftKey)
                        window.history.replaceState(
                          {
                            ...window.history.state,
                            stationReturn: { station: station.id, href: e.currentTarget.href },
                          },
                          "",
                        );
                    }}
                    aria-label={`Open ${feeder.name}, ${feeder.id}, at ${station.name}, ${station.id}`}
                  >
                    <span>
                      <strong>{feeder.name}</strong>
                      <small className="block text-muted">{feeder.id}</small>
                    </span>
                    <span className="text-right text-sm text-muted">
                      {base ? new URL(base).host : "This desk"} <b aria-hidden="true">→</b>
                    </span>
                  </a>
                </li>
              );
            })}
          </ul>
        </section>
      ))}
      {matches.length > 25 && (
        <nav aria-label="Directory pages" className="flex gap-4">
          {current > 1 && (
            <Link href={address(query, current - 1)} state={{ stationPage: address(query, current - 1) }}>
              Previous page
            </Link>
          )}
          {start + visible.length < matches.length && (
            <Link href={address(query, current + 1)} state={{ stationPage: address(query, current + 1) }}>
              Next page
            </Link>
          )}
        </nav>
      )}
    </>
  );
}

export function Stations({ url }: { url: URL }) {
  useDeskTitle("Station directory");
  const directory = useRead<Schema["StationDirectory"]>("/api/v1/stations");
  const query = url.searchParams.get("q") ?? "";
  const [term, setTerm] = useState(query);
  useEffect(() => setTerm(query), [query]);
  const requested = Number(url.searchParams.get("page"));
  return (
    <>
      <a href="#workspace" className="skip">
        Skip to station directory
      </a>
      <DeskHeader />
      <main id="workspace" tabIndex={-1} className="pt-8">
        <Link href="/">Network overview</Link>
        <h1>Station directory</h1>
        <p>Choose a feeder to open its replay.</p>
        <search className="my-6 block max-w-2xl">
          <form
            onSubmit={(e) => {
              e.preventDefault();
              navigate(address(term.trim()));
            }}
          >
            <label htmlFor="station-query">Find a station or feeder</label>
            <div className="flex items-stretch gap-2 [&_input]:flex-1 [&_button]:shrink-0">
              <input
                id="station-query"
                type="search"
                name="q"
                value={term}
                onChange={(event) => setTerm(event.currentTarget.value)}
                placeholder="Station, feeder name or ID"
              />
              <button type="submit">Search</button>
            </div>
          </form>
        </search>
        {directory.error ? (
          <p role="alert">
            {directory.error}{" "}
            <button type="button" onClick={directory.retry}>
              Retry
            </button>
          </p>
        ) : directory.data ? (
          <Results
            directory={directory.data}
            query={query}
            page={Number.isSafeInteger(requested) && requested > 0 ? requested : 1}
          />
        ) : (
          <p role="status">Loading stations…</p>
        )}
      </main>
    </>
  );
}
