// The parts every view shares. A state is its word, its icon and its tint together; every text
// is React text, never markup, so nothing the service or an address carries can become HTML.
import {
  type ComponentProps,
  type KeyboardEvent,
  type ReactNode,
  useEffect,
  useState,
  useSyncExternalStore,
} from "react";
import { Icon, type IconName, STATUS_ICON } from "./design/Icon";
import { instant, relative } from "./format";
import { Link } from "./navigation";
import type { Problem } from "./read";
import { lang, t } from "./words";

export type Tone = keyof typeof STATUS_ICON;
// Whole class names, so Tailwind finds them in the source.
const TINT: Record<Tone, string> = {
  critical: "bg-critical-fill text-critical",
  soon: "bg-soon-fill text-soon",
  done: "bg-done-fill text-done",
  info: "bg-info-fill text-info",
};

/** A state in a word. Without a tone it stays grey text. */
export function Status({ tone, children }: { tone?: Tone; children: ReactNode }) {
  if (!tone) return <span className="text-callout text-text-2">{children}</span>;
  return (
    <span
      data-status={tone}
      className={`inline-flex items-center gap-1 rounded-full py-0.5 pr-2 pl-1.5 text-callout font-semibold whitespace-nowrap ${TINT[tone]}`}
    >
      <Icon name={STATUS_ICON[tone]} size={14} className="shrink-0" />
      {children}
    </span>
  );
}

/** A state in a sentence. */
export function Notice({ tone, title, children }: { tone: Tone; title?: ReactNode; children?: ReactNode }) {
  return (
    <div data-status={tone} className={`flex items-start gap-2 rounded-control px-3 py-2 ${TINT[tone]}`}>
      <Icon name={STATUS_ICON[tone]} className="mt-px shrink-0" />
      <div className="min-w-0 wrap-anywhere">
        {title && <strong className="font-semibold">{title}</strong>}
        {children && <div className="text-text">{children}</div>}
      </div>
    </div>
  );
}

// The service's outcomes: accepted or refused is a fact of the exchange, never of the equipment.
const OUTCOME_TONE: Record<string, Tone> = {
  Confirmed: "done",
  "Peer reported release": "done",
  "Limit confirmed by MSB": "done",
  "Release confirmed by MSB": "done",
  Unconfirmed: "critical",
  Failsafe: "critical",
  Unknown: "critical",
  Stale: "critical",
  Inconsistent: "soon",
  "Feed-in": "soon",
  Shortfall: "critical",
  "Out of band": "critical",
  "Not kept": "critical",
  Refused: "critical",
  "Release refused": "critical",
  "Limit unresolved": "critical",
  "Limit withheld": "critical",
  "Release unresolved": "critical",
  "Not determinable": "critical",
  "Limit refused by MSB": "critical",
  "Release refused by MSB": "critical",
  "Release withheld": "critical",
};

/** An incident's outcome. A word this desk does not know is shown as the service sent it. */
export const Outcome = ({ outcome }: { outcome: string }) => (
  <Status tone={OUTCOME_TONE[outcome]}>{t.outcomes[outcome] ?? <Said>{outcome}</Said>}</Status>
);

/** Text the service wrote. It writes English, so a German page marks the change of language. */
export const Said = ({ children }: { children: ReactNode }) =>
  lang === "en" ? children : <span lang="en">{children}</span>;

export function Title({ children }: { children: string }) {
  return t.titles[children] ?? <Said>{children}</Said>;
}

const HALF_MINUTE = 30_000;
const everyHalfMinute = (update: () => void) => {
  const timer = window.setInterval(update, HALF_MINUTE);
  return () => window.clearInterval(timer);
};
/** How long ago, while the page stays open too. */
function Ago({ at }: { at: string }) {
  const now = useSyncExternalStore(everyHalfMinute, () => Math.floor(Date.now() / HALF_MINUTE));
  const since = relative(at, now * HALF_MINUTE + HALF_MINUTE - 1);
  return since && ` · ${since}`;
}

/** An instant in Berlin time; the service's own timestamp on hover. */
export function Time({ at, ago = false }: { at: string | null; ago?: boolean }) {
  if (!at) return "–";
  return (
    <>
      <time dateTime={at} title={at}>
        {instant(at)}
      </time>
      {ago && <Ago at={at} />}
    </>
  );
}

export function Panel({ className = "", ...props }: ComponentProps<"section">) {
  return (
    <section
      className={`panel min-w-0 rounded-panel border border-separator bg-surface p-4 ${className}`}
      {...props}
    />
  );
}

export function Head({
  id,
  title,
  note,
  children,
  focusable,
}: {
  id?: string;
  title: ReactNode;
  note?: ReactNode;
  children?: ReactNode;
  focusable?: boolean;
}) {
  return (
    <header className="mb-3 flex flex-wrap items-start justify-between gap-x-6 gap-y-2">
      <div className="min-w-0">
        <h2 id={id} tabIndex={focusable ? -1 : undefined} className="text-title2 font-semibold">
          {title}
        </h2>
        {note && <p className="text-callout text-text-2">{note}</p>}
      </div>
      {children}
    </header>
  );
}

const QUIET = "bg-fill text-text enabled:hover:bg-fill-strong";
const STRONG = "bg-accent text-text-on-accent enabled:hover:brightness-110";
const SHAPE =
  "inline-flex min-h-8 shrink-0 items-center justify-center gap-1.5 rounded-control px-3 text-headline no-underline transition-colors";

/** Every button is also an action in the command palette, by its name. */
export function Button({
  strong = false,
  icon,
  className = "",
  children,
  ...props
}: ComponentProps<"button"> & { strong?: boolean; icon?: IconName }) {
  return (
    <button
      type="button"
      data-action
      className={`${SHAPE} disabled:opacity-50 ${strong ? STRONG : QUIET} ${className}`}
      {...props}
    >
      {icon && <Icon name={icon} />}
      {children}
    </button>
  );
}

/** A choice of a few, one of them on. */
export function Segments<T extends string>({
  label,
  value,
  options,
  onChoose,
}: {
  label: string;
  value: T;
  options: readonly (readonly [T, string])[];
  onChoose: (value: T) => void;
}) {
  return (
    <fieldset className="inline-flex justify-self-start gap-0.5 rounded-control bg-fill p-0.5">
      <legend className="sr-only">{label}</legend>
      {options.map(([key, name]) => (
        <button
          key={key}
          type="button"
          data-action
          aria-pressed={key === value}
          onClick={() => onChoose(key)}
          className="min-h-7 rounded-[8px] px-3 text-callout text-text-2 aria-pressed:bg-surface-raised aria-pressed:font-semibold aria-pressed:text-text"
        >
          {name}
        </button>
      ))}
    </fieldset>
  );
}

/** Moves the focus within the page; the address stays what it was. */
export const Jump = ({ to, className, children }: { to: string; className?: string; children: string }) => (
  <a
    href={`#${to}`}
    className={className ?? "inline-flex min-h-6 items-center"}
    onClick={(e) => {
      e.preventDefault();
      document.getElementById(to)?.focus();
    }}
  >
    {children}
  </a>
);

/** A link that leads on, with its direction drawn beside it. */
export function Onward({
  back = false,
  children,
  ...props
}: ComponentProps<typeof Link> & { back?: boolean }) {
  return (
    <Link {...props} className={`inline-flex min-h-6 items-center gap-1 ${props.className ?? ""}`}>
      {back && <Icon name="back" size={14} className="shrink-0" />}
      <span>{children}</span>
      {!back && <Icon name="chevron" size={14} className="shrink-0" />}
    </Link>
  );
}

/** Label and value, side by side where there is room. */
export function Facts({ rows }: { rows: ([string, ReactNode] | false | null | undefined)[] }) {
  return (
    <dl className="grid gap-x-6 gap-y-2 sm:grid-cols-[minmax(9rem,auto)_minmax(0,1fr)]">
      {rows.map(
        (row) =>
          row && (
            <div key={row[0]} className="sm:contents">
              <dt className="text-text-2">{row[0]}</dt>
              <dd>{row[1]}</dd>
            </div>
          ),
      )}
    </dl>
  );
}

/** One figure a control room reads from a distance. */
export const Figure = ({ label, children }: { label: ReactNode; children: ReactNode }) => (
  <div className="min-w-0">
    <dt className="text-callout text-text-2">{label}</dt>
    <dd className="text-large-title font-semibold">{children}</dd>
  </div>
);

export function Disclosure({
  summary,
  children,
  className = "",
  ...props
}: Omit<ComponentProps<"details">, "title"> & { summary: ReactNode }) {
  return (
    <details className={className} {...props}>
      <summary className="inline-flex min-h-6 items-center gap-1 rounded-control font-semibold">
        <Icon name="chevron" size={14} className="chevron shrink-0 text-text-2 transition-[rotate]" />
        <span className="min-w-0 wrap-anywhere">{summary}</span>
      </summary>
      <div className="mt-2 pl-[18px]">{children}</div>
    </details>
  );
}

/** Arrow keys walk the rows of the list they are pressed in; Enter opens, as on any link. */
export function walk(event: KeyboardEvent<HTMLElement>) {
  const step = event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
  if (!step || event.metaKey || event.ctrlKey || event.altKey) return;
  const rows = [...event.currentTarget.querySelectorAll<HTMLElement>("a, summary")];
  const at = rows.indexOf(document.activeElement as HTMLElement);
  if (at < 0) return;
  event.preventDefault();
  rows[Math.min(rows.length - 1, Math.max(0, at + step))]?.focus();
}

/** The classes of a row that can be the current one. */
export const ROW =
  "block border-b border-separator px-4 py-2.5 text-text no-underline hover:bg-fill hover:no-underline focus-visible:-outline-offset-3 aria-[current]:bg-fill-strong";

export function SearchField({
  id,
  label,
  className = "",
  ...input
}: ComponentProps<"input"> & { id: string; label: string }) {
  return (
    <div className={className}>
      <label htmlFor={id} className="mb-1 block text-callout text-text-2">
        {label}
      </label>
      <div className="relative">
        <Icon name="search" className="pointer-events-none absolute top-2 left-2.5 text-text-2" />
        <input
          id={id}
          type="search"
          data-page-search
          autoComplete="off"
          spellCheck={false}
          className="h-8 w-full min-w-0 rounded-control border border-separator bg-surface pr-2 pl-8 placeholder:text-text-2"
          {...input}
        />
      </div>
    </div>
  );
}

export const FIELD =
  "h-8 min-w-0 max-w-full rounded-control border border-separator bg-surface px-2 text-text";

// ── The four states of a view ────────────────────────────────────────────────────────────────

/** What will appear here, and the one step that makes it appear. */
export function Empty({ title, children }: { title: ReactNode; children?: ReactNode }) {
  return (
    <div className="grid justify-items-start gap-2 py-6 text-text-2">
      <h2 className="text-title3 font-semibold text-text">{title}</h2>
      {children}
    </div>
  );
}

const WIDTHS = ["w-2/5", "w-4/5", "w-3/5", "w-3/4"];
/** Nothing for the first moments, then a skeleton in the content's shape. */
export function Loading({ children = t.states.loading, rows = 4 }: { children?: ReactNode; rows?: number }) {
  return (
    <div aria-busy="true">
      <p role="status" className="sr-only">
        {children}
      </p>
      <div aria-hidden="true" className="skeleton grid gap-3 py-2">
        {Array.from({ length: rows }, (_, i) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: The bars are identical and never reorder.
          <div key={i} className={`h-4 rounded-control bg-fill-strong ${WIDTHS[i % 4]}`} />
        ))}
      </div>
    </div>
  );
}

export function why(problem: Problem) {
  if (problem.status === undefined) return t.states.offline;
  return problem.status === 401 ? t.states.signIn : t.states.http(problem.status);
}

/** What failed, why, and the next step. The rest of the page keeps working. */
export function Failure({
  what,
  problem,
  onRetry,
  retry = t.states.retry,
  children,
}: {
  what: ReactNode;
  problem?: Problem;
  onRetry?: () => void;
  retry?: string;
  children?: ReactNode;
}) {
  return (
    <div role="alert" className="grid justify-items-start gap-2 py-2">
      <Notice tone="critical" title={what}>
        {problem && why(problem)}
        {children}
      </Notice>
      {onRetry && (
        <Button icon="renew" onClick={onRetry}>
          {retry}
        </Button>
      )}
    </div>
  );
}

/** What is missing from what is shown. */
export const Partial = ({ children }: { children: ReactNode }) => (
  <p className="flex items-start gap-1.5 text-callout text-text-2">
    <Icon name="info" size={14} className="shrink-0" />
    <span>{children}</span>
  </p>
);

/** Copies what `text` returns; if the browser refuses, `fallback` says what to do instead. */
export function Copy({
  text,
  children,
  done,
  fallback,
}: {
  text: () => string;
  children: string;
  done: string;
  fallback?: string;
}) {
  const [said, setSaid] = useState("");
  useEffect(() => {
    if (said !== done) return;
    const timer = window.setTimeout(() => setSaid(""), 4000);
    return () => window.clearTimeout(timer);
  }, [said, done]);
  async function copy() {
    const value = text();
    try {
      await navigator.clipboard.writeText(value);
      setSaid(done);
    } catch {
      setSaid(fallback ?? value);
    }
  }
  return (
    <span className="no-print inline-flex max-w-full flex-wrap items-center gap-2">
      <Button icon="copy" onClick={() => void copy()}>
        {children}
      </Button>
      <span role="status" className="min-w-0 text-callout wrap-anywhere text-text-2">
        {said}
      </span>
    </span>
  );
}

/** Links to the neighbouring pages of a list. */
export function Pages({
  label,
  previous,
  next,
  words = [t.states.previous, t.states.next],
  state,
}: {
  label: string;
  previous?: string;
  next?: string;
  words?: [string, string];
  state?: (href: string) => unknown;
}) {
  if (!previous && !next) return null;
  return (
    // biome-ignore lint/a11y/useSemanticElements: These are links, not form fields.
    <div role="group" aria-label={label} className="no-print flex flex-wrap gap-4 py-2">
      {previous && (
        <Onward back href={previous} state={state?.(previous)}>
          {words[0]}
        </Onward>
      )}
      {next && (
        <Onward href={next} state={state?.(next)}>
          {words[1]}
        </Onward>
      )}
    </div>
  );
}
