// The plants this desk can review, a page at a time. It only names them: opening a case reads
// its evidence, and nothing here says whether a plant responded.
import { useEffect, useRef, useState } from "react";
import { number } from "./format";
import { Link, path, setParams, whole } from "./navigation";
import { type Schema, useRead } from "./read";
import { Button, Disclosure, Empty, Failure, ROW, SearchField, walk } from "./ui";
import { kindTerm, t } from "./words";

const PAGE = 25;
type Page = Schema["PlantDirectory"];

const listFields = (context?: URL) => ({
  q: context?.searchParams.get("q") ?? undefined,
  offset: context?.searchParams.get("offset") ?? undefined,
});
export const fleetAddress = (context: URL) => path("/plants", listFields(context));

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
  const listed = context?.pathname === "/plants" || context?.searchParams.get("from") === "plants";
  return path("/plant-check", {
    plant,
    demo,
    attempt,
    history: history ? "1" : undefined,
    sha256: digest,
    ...listFields(context),
    from: listed ? "plants" : undefined,
  });
}

/** One page of the directory for the query in the address, read once typing pauses. */
export function usePlants(url: URL, wanted: boolean) {
  const query = url.searchParams.get("q") ?? "";
  const offset = whole(url.searchParams.get("offset"));
  const [settled, setSettled] = useState(query);
  useEffect(() => {
    if (settled === query) return;
    const timer = window.setTimeout(() => setSettled(query), 180);
    return () => window.clearTimeout(timer);
  }, [query, settled]);
  const read = useRead<Page>(
    wanted && settled === query
      ? path("/api/v1/plants", { q: kindTerm(query, t.plants.kind), offset: offset ? String(offset) : "" })
      : null,
  );
  return { query, offset, read };
}

function rangeLabel(page: Page, query: string) {
  const words = t.plants;
  if (!page.matched) return query ? words.noMatch : words.noneLoaded;
  if (!page.plants.length) return words.emptyPage;
  if (page.matched === page.plants.length && !query) return words.count(number(page.total), page.total === 1);
  if (page.matched === 1) return words.oneMatch;
  const first = number(page.offset + 1);
  const last = number(page.offset + page.plants.length);
  return words.range(first === last ? first : `${first}–${last}`, number(page.matched));
}

function Results({
  url,
  directory: { query, offset, read },
  current,
  demo,
}: {
  url: URL;
  directory: ReturnType<typeof usePlants>;
  current?: string;
  demo?: string;
}) {
  const page = read.data;
  const range = useRef<HTMLParagraphElement>(null);
  const links = useRef<HTMLUListElement>(null);
  const focusRange = useRef(false);
  const show = (q: string, start = 0, push = false) =>
    setParams(
      {
        q,
        offset: start ? String(start) : undefined,
        choose: url.pathname === "/plants" ? undefined : "1",
      },
      push,
    );
  useEffect(() => {
    if (!page) return;
    const { plantReturn, focusSearch, ...state } = window.history.state ?? {};
    if (focusSearch) {
      document.getElementById("find-plant")?.focus();
      window.history.replaceState(state, "");
      return;
    }
    if (plantReturn) {
      const row = Array.from(links.current?.querySelectorAll("a") ?? []).find(
        (a) => a.dataset.plant === plantReturn,
      );
      if (row) {
        row.focus();
        window.history.replaceState(state, "");
        return;
      }
    }
    if (focusRange.current) {
      focusRange.current = false;
      range.current?.focus();
    }
  }, [page]);
  function goToPage(start: number) {
    focusRange.current = true;
    show(query, start, true);
  }
  const last = page ? Math.floor((page.matched - 1) / PAGE) * PAGE : 0;
  const many = page !== undefined && page.matched > PAGE * 2;
  return (
    <section aria-label={t.plants.list}>
      <div className="grid gap-2 px-4 pt-4 pb-3">
        <SearchField
          id="find-plant"
          label={t.plants.find}
          placeholder={t.plants.hint}
          value={query}
          onChange={(e) => show(e.target.value)}
        />
        <p ref={range} tabIndex={-1} role="status" className="text-callout text-text-2">
          {page ? rangeLabel(page, query) : !read.problem && t.plants.finding}
        </p>
        {read.problem &&
          (read.problem.status === 400 ? (
            <Failure what={t.plants.tooLong} />
          ) : (
            <Failure
              what={t.plants.listFailed}
              problem={read.problem}
              onRetry={read.retry}
              retry={t.plants.retryList}
            />
          ))}
        {page?.matched === 0 && query && (
          <Button
            className="justify-self-start"
            onClick={() => {
              show("");
              document.getElementById("find-plant")?.focus();
            }}
          >
            {t.plants.clear}
          </Button>
        )}
        {page && page.matched > 0 && !page.plants.length && (
          <Button className="justify-self-start" onClick={() => goToPage(0)}>
            {t.plants.firstPage}
          </Button>
        )}
      </div>
      {page && page.plants.length > 0 && (
        <ul ref={links} onKeyDown={walk} className="border-t border-separator">
          {page.plants.map((plant) => (
            <li key={plant.id}>
              <Link
                href={caseAddress(plant.id, {
                  demo: plant.demos.find((slug) => slug === demo),
                  history: (plant.attempt_count ?? 0) > 1,
                  context: url,
                })}
                leave={{ plantReturn: plant.id }}
                data-plant={plant.id}
                aria-current={plant.id === current ? "page" : undefined}
                className={ROW}
              >
                <strong className="block font-semibold">{plant.name}</strong>
                <span className="block text-callout text-text-2">
                  {t.plants.kind[plant.kind]} · {plant.id}
                  {plant.attempt_count && plant.attempt_count > 1
                    ? ` · ${t.plants.attempts(number(plant.attempt_count))}`
                    : ""}
                </span>
              </Link>
            </li>
          ))}
        </ul>
      )}
      {page && page.plants.length > 0 && (offset > 0 || page.next_offset !== null) && (
        <fieldset className="flex flex-wrap gap-1.5 px-4 py-3">
          <legend className="sr-only">{t.plants.pages}</legend>
          {many && (
            <Button aria-label={t.plants.firstPage} disabled={offset === 0} onClick={() => goToPage(0)}>
              {t.plants.first}
            </Button>
          )}
          <Button
            aria-label={t.plants.previousPage}
            disabled={offset === 0}
            onClick={() => goToPage(Math.max(0, offset - PAGE))}
          >
            {t.states.previous}
          </Button>
          <Button
            aria-label={t.plants.nextPage}
            disabled={page.next_offset === null}
            onClick={() => goToPage(page.next_offset ?? offset)}
          >
            {t.states.next}
          </Button>
          {many && (
            <Button
              aria-label={t.plants.lastPage}
              disabled={page.next_offset === null}
              onClick={() => goToPage(last)}
            >
              {t.plants.last}
            </Button>
          )}
        </fieldset>
      )}
    </section>
  );
}

type Props = React.ComponentProps<typeof Results>;

/** The directory as a pane of its own. */
export const PlantList = (props: Props) => (
  <div className="no-print border-separator lg:sticky lg:top-(--topbar) lg:h-[calc(100dvh-var(--topbar))] lg:overflow-y-auto lg:border-r">
    <Results {...props} />
  </div>
);

/** The directory folded above a case, where there is one pane. */
export function PlantChooser(props: Props) {
  const { url, current, directory } = props;
  const open = url.searchParams.has("choose") || !current;
  const toggle = (next: boolean) => setParams({ choose: next ? "1" : undefined });
  return (
    <Disclosure
      className="plant-directory no-print border-b border-separator py-2 [&>div]:pl-0 [&>summary]:mx-4"
      open={open}
      summary={
        <>
          {t.plants.choose}{" "}
          {directory.read.data && (
            <span className="font-normal text-text-2">
              {t.plants.available(number(directory.read.data.total))}
            </span>
          )}
        </>
      }
      onToggle={(e) => {
        if (e.currentTarget.open !== open) toggle(e.currentTarget.open);
      }}
      onKeyDown={(e) => {
        if (e.key === "Escape" && e.currentTarget.open && current) {
          e.preventDefault();
          e.currentTarget.querySelector("summary")?.focus();
          toggle(false);
        }
      }}
    >
      <Results {...props} />
    </Disclosure>
  );
}

export const NothingChosen = () => (
  <div className="px-4 md:px-(--page-gutter)">
    <Empty title={t.plants.choose}>
      <p>{t.plants.select}</p>
    </Empty>
  </div>
);
