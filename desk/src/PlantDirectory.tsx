import { useEffect, useRef, useState } from "react";
import { DeskHeader } from "./DeskHeader";
import { type Schema, useRead } from "./read";
import { useDeskTitle } from "./replay-navigation";

function listParams(context?: URL) {
  const params = new URLSearchParams();
  for (const key of ["q", "offset"]) {
    const value = context?.searchParams.get(key);
    if (value) params.set(key, value);
  }
  return params;
}

export function fleetAddress(context: URL) {
  const params = listParams(context);
  return params.size ? `/plants?${params}` : "/plants";
}

export function caseAddress(
  plant: string,
  {
    demo,
    attempt,
    digest,
    history,
    context,
  }: { demo?: string; attempt?: string; digest?: string; history?: boolean; context?: URL } = {},
) {
  const params = new URLSearchParams({ plant });
  if (demo) params.set("demo", demo);
  if (attempt) params.set("attempt", attempt);
  if (history) params.set("history", "1");
  if (digest) params.set("sha256", digest);
  for (const [key, value] of listParams(context)) params.set(key, value);
  if (context?.pathname === "/plants" || context?.searchParams.get("from") === "plants")
    params.set("from", "plants");
  return `/plant-check?${params}`;
}

function updateList(q: string, offset: number, open: boolean, addPage = false) {
  const url = new URL(window.location.href);
  for (const [key, value] of [
    ["q", q],
    ["offset", offset ? String(offset) : ""],
    ["choose", open && url.pathname !== "/plants" ? "1" : ""],
  ]) {
    if (value) url.searchParams.set(key, value);
    else url.searchParams.delete(key);
  }
  if (addPage) window.history.pushState(null, "", url);
  else window.history.replaceState(null, "", url);
  window.dispatchEvent(new PopStateEvent("popstate"));
}

const pageSize = 25;
const number = new Intl.NumberFormat("en-GB");

function rangeLabel(page: Schema["PlantDirectory"], query: string, fleet: boolean) {
  if (!page.matched) return query ? "No matching plants" : "No plants loaded";
  if (!page.plants.length) return "This page has no results.";
  if (page.matched === page.plants.length && !query)
    return fleet ? `${number.format(page.total)} ${page.total === 1 ? "plant" : "plants"}` : "";
  if (page.matched === 1) return "1 matching plant";
  const first = number.format(page.offset + 1);
  const last = number.format(page.offset + page.plants.length);
  return `${first === last ? first : `${first}–${last}`} of ${number.format(page.matched)} plants`;
}

export function PlantDirectory({ url, current, demo }: { url: URL; current?: string; demo?: string }) {
  const query = url.searchParams.get("q") ?? "";
  const requested = Number(url.searchParams.get("offset"));
  const offset = Number.isSafeInteger(requested) && requested > 0 ? requested : 0;
  const fleet = url.pathname === "/plants";
  useDeskTitle(fleet ? "Plant reviews" : null);
  const open = url.searchParams.has("choose") || !current;
  const [settled, setSettled] = useState(query);
  const trigger = useRef<HTMLElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const [feeder, setFeeder] = useState<string>();
  useEffect(() => {
    if (fleet && window.history.state?.focusPlantSearch) {
      input.current?.focus();
      const { focusPlantSearch: _, ...state } = window.history.state;
      window.history.replaceState(state, "");
    }
  }, [fleet]);
  const focusRange = useRef(false);
  const range = useRef<HTMLElement>(null);
  const links = useRef<HTMLUListElement>(null);

  useEffect(() => {
    if (settled === query) return;
    const timer = window.setTimeout(() => setSettled(query), 180);
    return () => window.clearTimeout(timer);
  }, [query, settled]);

  const params = new URLSearchParams();
  if (query.trim()) params.set("q", query.trim());
  if (offset) params.set("offset", String(offset));
  const result = useRead<Schema["PlantDirectory"]>(
    settled === query ? `/api/v1/plants${params.size ? `?${params}` : ""}` : null,
  );
  const page = result.data;
  useEffect(() => {
    if (page) setFeeder(page.feeder);
  }, [page]);
  useEffect(() => {
    const id = window.history.state?.plantReturn;
    if (!open || !page) return;
    if (id) {
      const row = Array.from(links.current?.querySelectorAll("a") ?? []).find((a) => a.dataset.plant === id);
      if (row) {
        row.focus();
        window.history.replaceState(null, "");
        return;
      }
    }
    if (focusRange.current) {
      focusRange.current = false;
      range.current?.focus();
    }
  }, [page, open]);

  function goToPage(start: number) {
    focusRange.current = true;
    updateList(query, start, true, true);
  }
  const results = (
    <nav aria-label="Available plants">
      <label htmlFor="find-plant">Find a plant</label>
      <input
        id="find-plant"
        type="search"
        placeholder="Name, ID, type or work order"
        value={query}
        ref={input}
        onChange={(event) => updateList(event.target.value, 0, true)}
      />
      <small ref={range} tabIndex={-1} role="status">
        {page ? rangeLabel(page, query, fleet) : !result.error && "Finding plants…"}
      </small>
      {result.error ? (
        <p role="alert">
          {result.status === 400 ? (
            "Shorten your search and try again."
          ) : (
            <>
              Plant list unavailable.{" "}
              <button type="button" onClick={result.retry}>
                Retry plant list
              </button>
            </>
          )}
        </p>
      ) : (
        page && (
          <>
            {page.plants.length > 0 && (
              <ul ref={links} key={`${query}:${page.offset}`}>
                {page.plants.map((plant) => (
                  <li key={plant.id}>
                    <a
                      href={caseAddress(plant.id, {
                        demo: plant.demos.find((slug) => slug === demo),
                        history: (plant.attempt_count ?? 0) > 1,
                        context: url,
                      })}
                      data-plant={plant.id}
                      onClick={(e) => {
                        if (!e.button && !e.metaKey && !e.altKey && !e.ctrlKey && !e.shiftKey)
                          window.history.replaceState({ plantReturn: plant.id }, "");
                      }}
                      aria-current={plant.id === current ? "page" : undefined}
                    >
                      <span>
                        <strong>{plant.name}</strong>
                        <small>
                          {plant.kind === "storage" ? "Storage" : "Generation"} · {plant.id}
                          {plant.attempt_count && plant.attempt_count > 1
                            ? ` · ${plant.attempt_count} attempts`
                            : ""}
                        </small>
                      </span>
                      <span className="plant-link-end" aria-hidden="true">
                        {plant.id === current ? "Selected" : "→"}
                      </span>
                    </a>
                  </li>
                ))}
              </ul>
            )}
            {page.matched === 0 && query && (
              <button
                type="button"
                onClick={() => {
                  updateList("", 0, true);
                  input.current?.focus();
                }}
              >
                Clear search
              </button>
            )}
            {page.matched > 0 && !page.plants.length && (
              <button type="button" onClick={() => goToPage(0)}>
                First page
              </button>
            )}
            {page.plants.length > 0 && (offset > 0 || page.next_offset !== null) && (
              <fieldset className="plant-pages" aria-label="Plant directory pages">
                {page.matched > pageSize * 2 && (
                  <button
                    type="button"
                    aria-label="First page"
                    disabled={offset === 0}
                    onClick={() => goToPage(0)}
                  >
                    First
                  </button>
                )}
                <button
                  type="button"
                  aria-label="Previous page"
                  disabled={offset === 0}
                  onClick={() => goToPage(Math.max(0, offset - pageSize))}
                >
                  Previous
                </button>
                <button
                  type="button"
                  aria-label="Next page"
                  disabled={page.next_offset === null}
                  onClick={() => goToPage(page.next_offset ?? offset)}
                >
                  Next
                </button>
                {page.matched > pageSize * 2 && (
                  <button
                    type="button"
                    aria-label="Last page"
                    disabled={page.next_offset === null}
                    onClick={() => goToPage(Math.floor((page.matched - 1) / pageSize) * pageSize)}
                  >
                    Last
                  </button>
                )}
              </fieldset>
            )}
          </>
        )
      )}
    </nav>
  );
  if (fleet)
    return (
      <>
        <a className="skip" href="#workspace">
          Skip to plant directory
        </a>
        <DeskHeader home="root" />
        <main id="workspace" tabIndex={-1} className="plant-directory plant-fleet">
          {feeder && (
            <a className="plant-return" href={`/?${new URLSearchParams({ feeder })}`}>
              ← Network overview · {feeder}
            </a>
          )}
          <h1>Plant reviews</h1>
          <p>Choose a plant to review its controllability check.</p>
          {results}
        </main>
      </>
    );
  return (
    <details
      className="plant-directory"
      open={open}
      onToggle={(event) => {
        if (event.currentTarget.open !== open) updateList(query, offset, event.currentTarget.open);
      }}
      onKeyDown={(event) => {
        if (event.key === "Escape" && event.currentTarget.open && current) {
          event.preventDefault();
          trigger.current?.focus();
          event.currentTarget.open = false;
          updateList(query, offset, false);
        }
      }}
    >
      <summary ref={trigger}>
        Choose plant {page && <span>{number.format(page.total)} available</span>}
      </summary>
      {results}
    </details>
  );
}
