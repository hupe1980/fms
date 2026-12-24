// The frame around every view: the rail (a sheet on narrow screens), the top bar with the place
// and the command palette, the band that says where the data comes from and how old it is.
import { type ReactNode, useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { Icon, type IconName } from "./design/Icon";
import { address, Link, navigate, path, plainClick, setParams, toContent, useDeskTitle } from "./navigation";
import { type Schema, useRead } from "./read";
import { Button, Jump, Said, Time } from "./ui";
import { lang, serviceTerm, t } from "./words";

export type Area = keyof typeof t.areas;
const AREAS: Record<Area, { href: string; icon: IconName }> = {
  network: { href: "/", icon: "flow" },
  incidents: { href: "/incidents", icon: "tray" },
  telemetry: { href: "/telemetry", icon: "bars" },
  stations: { href: "/stations", icon: "grid" },
  master: { href: "/master-data", icon: "doc" },
  config: { href: "/configuration", icon: "tune" },
  plants: { href: "/plants", icon: "check" },
  profile: { href: "/control-profile", icon: "renew" },
};

type Source = Schema["Source"];
/**
 * The areas this desk serves; a model without observations has no incidents to show. Until the
 * service has said what it serves, only the page on screen is certain.
 */
export function feederAreas(source: Source | undefined, current: Area): Area[] {
  if (!source) return [current];
  const recorded = !source.commissioning_only;
  return (Object.keys(AREAS) as Area[]).filter(
    (area) =>
      ({
        telemetry: false,
        stations: source.has_station_directory,
        plants: source.has_plant_reviews,
        incidents: recorded,
        profile: recorded,
      })[area as string] ?? true,
  );
}

let known: Source | undefined;
/** The feeder this desk has loaded, for pages that do not show it themselves. Read once. */
export function useSource(wanted: boolean) {
  const { data } = useRead<Schema["FeederView"]>(wanted && !known ? "/api/v1/feeder" : null);
  if (data) known = data.source;
  return wanted ? known : undefined;
}
export const remember = (source: Source | undefined) => {
  if (source) known = source;
};

/** What the service said last, if it is still about this feeder. */
export const remembered = (feeder?: string) => (feeder && known?.feeder !== feeder ? undefined : known);

const narrow = window.matchMedia("(width < 48rem)");
function subscribeNarrow(update: () => void) {
  narrow.addEventListener("change", update);
  return () => narrow.removeEventListener("change", update);
}

/** A native dialog: the browser keeps the focus inside and gives it back. */
function Sheet({
  label,
  onClose,
  className,
  children,
}: {
  label: string;
  onClose: () => void;
  className: string;
  children: ReactNode;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => dialog.current?.showModal(), []);
  return (
    // biome-ignore lint/a11y/useKeyWithClickEvents: Esc closes a native dialog already.
    <dialog
      ref={dialog}
      aria-label={label}
      onClose={onClose}
      onClick={(e) => e.target === e.currentTarget && e.currentTarget.close()}
      className={`text-text ${className}`}
    >
      {children}
    </dialog>
  );
}
const closeSheet = (e: { currentTarget: Element }) => e.currentTarget.closest("dialog")?.close();

function Languages() {
  return (
    <fieldset className="flex items-center gap-1">
      <legend className="sr-only">{t.shell.language}</legend>
      {(
        [
          ["de", "Deutsch"],
          ["en", "English"],
        ] as const
      ).map(([code, name]) => (
        <a
          key={code}
          href={path(window.location.pathname, { lang: code })}
          lang={code}
          hrefLang={code}
          aria-current={code === lang ? "true" : undefined}
          onClick={(e) => {
            if (!plainClick(e)) return;
            e.preventDefault();
            setParams({ lang: code });
          }}
          className="inline-flex min-h-7 items-center rounded-control px-2 text-callout text-text-2 no-underline hover:bg-fill aria-[current]:font-semibold aria-[current]:text-text"
        >
          {name}
        </a>
      ))}
    </fieldset>
  );
}

function Rail({
  areas,
  current,
  onKeys,
  sheet = false,
}: {
  areas: Area[];
  current?: Area;
  onKeys: () => void;
  sheet?: boolean;
}) {
  return (
    <div className="flex h-full flex-col gap-4 p-3">
      <p className="flex h-7 items-center gap-2 px-2">
        <strong className="text-title3 font-semibold">{t.brand.name}</strong>
        <span className="flex-1 text-text-2">{t.brand.desk}</span>
        {sheet && <Button onClick={closeSheet}>{t.shell.closeMenu}</Button>}
      </p>
      <nav aria-label={t.shell.rail} className="min-h-0 flex-1 overflow-y-auto">
        <ul className="grid gap-0.5">
          {areas.map((area) => (
            <li key={area}>
              <Link
                href={AREAS[area].href}
                state={{ focusSearch: area === "plants" }}
                aria-current={area === current ? "page" : undefined}
                aria-keyshortcuts={`g ${t.areaKeys[area]}`}
                onClickCapture={closeSheet}
                className="flex min-h-8 items-center gap-2.5 rounded-control px-2 text-text no-underline hover:bg-fill hover:no-underline focus-visible:-outline-offset-3 aria-[current]:bg-fill-strong aria-[current]:font-semibold"
              >
                <Icon name={AREAS[area].icon} className="shrink-0 text-text-2" />
                {t.areas[area]}
              </Link>
            </li>
          ))}
        </ul>
      </nav>
      <div className="grid justify-items-start gap-1">
        <button
          type="button"
          onClick={(e) => {
            closeSheet(e);
            onKeys();
          }}
          className="inline-flex min-h-7 items-center gap-2 rounded-control px-2 text-callout text-text-2 hover:bg-fill"
        >
          {t.shell.keys} <Key>?</Key>
        </button>
        <Languages />
      </div>
    </div>
  );
}

const Key = ({ children }: { children: ReactNode }) => (
  <kbd className="inline-grid min-w-5 place-items-center rounded-[5px] border border-separator bg-surface px-1 font-sans text-caption text-text-2">
    {children}
  </kbd>
);

const command = /Mac|iP/.test(navigator.platform) ? "⌘" : "Ctrl ";

function Keys({ areas, onClose }: { areas: Area[]; onClose: () => void }) {
  const general: [string[], string][] = [
    [["↑", "↓"], t.keys.move],
    [["↵"], t.keys.open],
    [["Esc"], t.keys.back],
    [["/"], t.keys.search],
    [[`${command}K`], t.keys.palette],
    [["?"], t.keys.list],
  ];
  const row = (keys: ReactNode, does: string) => (
    <div key={does} className="contents">
      <dt className="flex items-center gap-1">{keys}</dt>
      <dd>{does}</dd>
    </div>
  );
  return (
    <Sheet
      label={t.keys.title}
      onClose={onClose}
      className="m-auto w-[min(30rem,calc(100vw-2rem))] rounded-panel border border-separator bg-surface-raised p-5"
    >
      <div className="mb-4 flex items-center justify-between gap-4">
        <h2 className="text-title2 font-semibold">{t.keys.title}</h2>
        <Button onClick={closeSheet}>{t.keys.close}</Button>
      </div>
      <dl className="grid grid-cols-[auto_1fr] items-center gap-x-6 gap-y-2">
        {general.map(([keys, does]) =>
          row(
            keys.map((key) => <Key key={key}>{key}</Key>),
            does,
          ),
        )}
        {areas.map((area) =>
          row(
            <>
              <Key>g</Key> <span className="text-caption text-text-2">{t.keys.followed}</span>{" "}
              <Key>{t.areaKeys[area]}</Key>
            </>,
            t.areas[area],
          ),
        )}
      </dl>
    </Sheet>
  );
}

type Command = { id: string; kind: string; name: string; hint?: string; run: () => void };

/** Every area and every action on screen, by name; a term nothing matches becomes a search. */
function Palette({ areas, onKeys, onClose }: { areas: Area[]; onKeys: () => void; onClose: () => void }) {
  const [query, setQuery] = useState("");
  const [at, setAt] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  const go = (href: string) => () => navigate(href, null, toContent);
  // The page's own buttons, read once: the page behind an open dialog stays as it is.
  const [actions] = useState<Command[]>(() =>
    [...document.querySelectorAll<HTMLButtonElement>("#workspace button[data-action]:enabled")]
      .filter((button) => button.checkVisibility())
      .map((button, i) => ({
        id: `action-${i}`,
        kind: t.palette.action,
        name: button.getAttribute("aria-label") ?? button.textContent ?? "",
        run: () => {
          button.focus();
          button.click();
        },
      })),
  );
  const term = query.trim();
  const commands: Command[] = [
    ...areas.map((area) => ({
      id: area,
      kind: t.palette.go,
      name: t.areas[area],
      hint: `g ${t.areaKeys[area]}`,
      run: go(AREAS[area].href),
    })),
    ...actions,
    { id: "keys", kind: t.palette.action, name: t.shell.keys, hint: "?", run: onKeys },
    lang === "de"
      ? { id: "lang", kind: t.palette.action, name: t.palette.english, run: () => setParams({ lang: "en" }) }
      : { id: "lang", kind: t.palette.action, name: t.palette.german, run: () => setParams({ lang: "de" }) },
  ].filter((c) =>
    term
      .toLowerCase()
      .split(/\s+/)
      .every((word) => c.name.toLowerCase().includes(word)),
  );
  if (term) {
    const searches: Partial<Record<Area, [string, string]>> = {
      incidents: [t.palette.inIncidents(term), address(undefined, serviceTerm(term))],
      master: [t.palette.inMaster(term), path("/master-data", { q: term })],
      stations: [t.palette.inStations(term), path("/stations", { q: term })],
      plants: [t.palette.inPlants(term), path("/plants", { q: term })],
    };
    for (const area of areas) {
      const search = searches[area];
      if (search)
        commands.push({ id: `find-${area}`, kind: t.palette.find, name: search[0], run: go(search[1]) });
    }
  }
  const active = Math.min(at, commands.length - 1);
  function run(entry: Command | undefined) {
    if (!entry) return;
    // Closed at once, not with the dialog's own later event: the next key may open it again.
    list.current?.closest("dialog")?.close();
    onClose();
    entry.run();
  }
  return (
    <Sheet
      label={t.palette.title}
      onClose={onClose}
      className="mx-auto mt-[12vh] mb-auto w-[min(36rem,calc(100vw-1.5rem))] overflow-hidden rounded-panel border border-separator bg-surface-raised p-0"
    >
      <div className="relative border-b border-separator">
        <Icon name="search" className="pointer-events-none absolute top-4 left-4 text-text-2" />
        <input
          role="combobox"
          aria-label={t.palette.title}
          aria-expanded
          aria-controls="commands"
          aria-activedescendant={commands[active] ? `command-${commands[active].id}` : undefined}
          placeholder={t.palette.placeholder}
          autoComplete="off"
          spellCheck={false}
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setAt(0);
          }}
          onKeyDown={(e) => {
            const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
            if (step) {
              e.preventDefault();
              const next = (active + step + commands.length) % Math.max(1, commands.length);
              setAt(next);
              list.current?.children[next]?.scrollIntoView({ block: "nearest" });
            } else if (e.key === "Enter") {
              e.preventDefault();
              run(commands[active]);
            }
          }}
          className="h-12 w-full bg-transparent pr-4 pl-11 text-title3 focus-visible:-outline-offset-3 placeholder:text-text-2"
        />
      </div>
      <div
        ref={list}
        id="commands"
        role="listbox"
        aria-label={t.palette.results}
        className="max-h-[min(24rem,60vh)] overflow-y-auto p-1.5"
      >
        {commands.map((entry, i) => (
          // biome-ignore lint/a11y/useKeyWithClickEvents: The input above moves and runs the active option.
          <div
            key={entry.id}
            id={`command-${entry.id}`}
            role="option"
            aria-selected={i === active}
            tabIndex={-1}
            onClick={() => run(entry)}
            onPointerMove={() => setAt(i)}
            className="flex min-h-8 cursor-pointer items-center gap-3 rounded-control px-3 py-1 aria-selected:bg-fill-strong"
          >
            <span className="min-w-0 flex-1 wrap-anywhere">{entry.name}</span>
            {entry.hint && <Key>{entry.hint}</Key>}
            <span className="w-14 text-right text-caption text-text-2">{entry.kind}</span>
          </div>
        ))}
      </div>
      <p role="status" className={commands.length ? "sr-only" : "px-4 pb-4 text-text-2"}>
        {commands.length ? "" : t.palette.none}
      </p>
    </Sheet>
  );
}

/** The person the operator's proxy signed in, when the desk names its operator. */
function SignedIn() {
  const { data } = useRead<Schema["Session"]>("/api/v1/session");
  const operator = data?.operator;
  if (!operator) return null;
  return (
    <span
      className="inline-flex max-w-56 shrink-0 items-center gap-1.5 text-callout"
      title={`${t.shell.signedIn} ${operator}`}
    >
      <Icon name="person" className="shrink-0 text-text-2" />
      <span className="sr-only">{t.shell.signedIn} </span>
      <span className="truncate max-sm:sr-only">{operator}</span>
    </span>
  );
}

/** Where the data comes from and how old it is, on every page that shows a feeder. */
export function Band({ source }: { source: Source }) {
  const at = source.last_tick_at ?? source.last_event;
  return (
    <>
      <span className="font-semibold text-text">
        <Said>{source.source_mode}</Said>
      </span>
      {source.commissioning_only ? (
        <span>{t.band.commissioning}</span>
      ) : (
        <>
          <span>{t.band.snapshot}</span>
          <span>
            {at ? (
              <>
                {source.last_tick_at ? t.band.lastTick : t.band.lastRecord} · <Time at={at} ago />
              </>
            ) : (
              t.band.noTime
            )}
          </span>
        </>
      )}
    </>
  );
}

export function SourceFooter({ source }: { source: Source }) {
  return (
    <>
      <span className="font-semibold">
        <Said>{source.integrity}</Said>
      </span>
      {!source.commissioning_only && (
        <span>
          {t.band.head} · {source.head}
        </span>
      )}
      {source.input_sha256 && (
        <span>
          {t.band.input} · {source.input_sha256}
        </span>
      )}
    </>
  );
}

const typing = (target: EventTarget | null) =>
  target instanceof Element &&
  target.closest("input:not([type=range], [type=file]), textarea, select, [contenteditable]") !== null;

export function Shell({
  area,
  areas,
  title,
  place,
  scope,
  tab,
  band,
  footer,
  stopped = false,
  onBack,
  children,
}: {
  area?: Area;
  areas: Area[];
  title: string;
  /** What the title belongs to, shown under it. */
  place?: string;
  /** The verified feeder or case, for the window title only. */
  scope?: string;
  /** The window title, if it says more than the area. */
  tab?: string;
  band?: ReactNode;
  footer?: ReactNode;
  /** The view was withheld: the reason carries the heading. */
  stopped?: boolean;
  /** What Esc steps back to. */
  onBack?: () => void;
  children: ReactNode;
}) {
  useDeskTitle(tab ?? (area && !stopped ? t.areas[area] : title), scope);
  const isNarrow = useSyncExternalStore(subscribeNarrow, () => narrow.matches);
  const [sheet, setSheet] = useState<"menu" | "palette" | "keys">();
  const close = useCallback((which: string) => setSheet((open) => (open === which ? undefined : open)), []);
  const armed = useRef(0);
  useEffect(() => {
    function onKey(e: globalThis.KeyboardEvent) {
      if (e.key.toLowerCase() === "k" && (e.metaKey || e.ctrlKey) && !e.shiftKey && !e.altKey) {
        e.preventDefault();
        setSheet((open) => open ?? "palette");
        return;
      }
      if (e.defaultPrevented || e.metaKey || e.ctrlKey || e.altKey) return;
      if (typing(e.target) || document.querySelector("dialog[open]")) return;
      const after = armed.current > e.timeStamp;
      armed.current = 0;
      const target = after && areas.find((a) => t.areaKeys[a] === e.key);
      if (target) {
        e.preventDefault();
        navigate(AREAS[target].href, null, toContent);
      } else if (e.key === "g") {
        armed.current = e.timeStamp + 1500;
      } else if (e.key === "/") {
        e.preventDefault();
        const field = [...document.querySelectorAll<HTMLInputElement>("[data-page-search]")].find((x) =>
          x.checkVisibility(),
        );
        if (field) {
          field.focus();
          field.select();
        } else setSheet("palette");
      } else if (e.key === "?") {
        e.preventDefault();
        setSheet("keys");
      } else if (e.key === "Escape" && onBack) {
        e.preventDefault();
        onBack();
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [areas, onBack]);
  const rail = <Rail areas={areas} current={area} onKeys={() => setSheet("keys")} sheet={isNarrow} />;
  return (
    <>
      <Jump
        to="workspace"
        className="no-print sr-only z-20 rounded-control bg-surface-raised px-4 py-2 focus:not-sr-only focus:fixed focus:top-2 focus:left-2"
      >
        {t.shell.skip}
      </Jump>
      <div className="min-h-dvh md:grid md:grid-cols-[var(--rail)_minmax(0,1fr)]">
        {!isNarrow && (
          <div
            data-chrome
            className="sticky top-0 h-dvh border-r border-separator bg-sidebar [view-transition-name:rail]"
          >
            {rail}
          </div>
        )}
        <div className="flex min-h-dvh min-w-0 flex-col">
          <header
            data-chrome
            className="material sticky top-0 z-10 flex h-(--topbar) items-center gap-3 border-b border-separator px-4 md:px-(--page-gutter)"
          >
            {isNarrow && (
              <button
                type="button"
                aria-label={t.shell.menu}
                onClick={() => setSheet("menu")}
                className="-ml-1 grid size-8 shrink-0 place-items-center rounded-control hover:bg-fill"
              >
                <Icon name="menu" size={20} />
              </button>
            )}
            <div className="min-w-0 flex-1">
              {stopped ? (
                <p className="truncate text-title3 font-semibold">{t.brand.desk}</p>
              ) : (
                <h1 className="truncate text-title3 font-semibold">{title}</h1>
              )}
              {place && !stopped && <p className="truncate text-caption text-text-2">{place}</p>}
            </div>
            <button
              type="button"
              aria-label={t.shell.search}
              aria-keyshortcuts="Control+K Meta+K"
              onClick={() => setSheet("palette")}
              className="flex h-8 shrink-0 items-center gap-2 rounded-control bg-fill px-2.5 text-text-2 hover:bg-fill-strong lg:w-72"
            >
              <Icon name="search" />
              <span className="flex-1 text-left max-lg:hidden">{t.shell.search}</span>
              <span className="max-lg:hidden">
                <Key>{command}K</Key>
              </span>
            </button>
            <SignedIn />
          </header>
          {band && (
            // biome-ignore lint/a11y/useSemanticElements: A note about the page, not a form group.
            <div
              role="group"
              aria-label={t.shell.evidence}
              className="flex flex-wrap gap-x-4 gap-y-0.5 border-b border-separator px-4 py-1.5 text-callout text-text-2 md:px-(--page-gutter)"
            >
              {band}
            </div>
          )}
          <main id="workspace" tabIndex={-1} className="min-w-0 flex-1 outline-none">
            {stopped ? (
              <div className="measure mx-auto grid gap-4 px-4 py-12">
                <h1 className="text-title1 font-semibold">{title}</h1>
                {children}
              </div>
            ) : (
              children
            )}
          </main>
          {footer && (
            <footer className="flex flex-wrap gap-x-4 gap-y-0.5 border-t border-separator px-4 py-2 text-caption wrap-anywhere text-text-2 md:px-(--page-gutter)">
              {footer}
            </footer>
          )}
        </div>
      </div>
      {sheet === "menu" && isNarrow && (
        <Sheet
          label={t.shell.rail}
          onClose={() => close("menu")}
          className="m-0 h-dvh max-h-none w-(--rail) border-r border-separator bg-sidebar p-0"
        >
          {rail}
        </Sheet>
      )}
      {sheet === "palette" && (
        <Palette areas={areas} onKeys={() => setSheet("keys")} onClose={() => close("palette")} />
      )}
      {sheet === "keys" && <Keys areas={areas} onClose={() => close("keys")} />}
    </>
  );
}
