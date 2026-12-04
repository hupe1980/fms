import { Link } from "./navigation";
import { type Schema, useRead } from "./read";

type Props = {
  mode?: string;
  home?: "replay" | "root" | "none";
};

/** The person the operator's proxy signed in, when the desk names its operator (spec 044). */
function SignedIn() {
  const { data } = useRead<Schema["Session"]>("/api/v1/session");
  const operator = data?.operator;
  if (!operator) return null;
  return (
    <span
      className="inline-flex max-w-64 items-center gap-2 rounded-full bg-white/10 py-1 pr-3 pl-1 text-xs font-medium text-white"
      title={`Signed in as ${operator}`}
    >
      <span
        aria-hidden="true"
        className="grid size-6 place-items-center rounded-full bg-mint text-[0.7rem] font-bold text-ink uppercase"
      >
        {operator.trim().charAt(0)}
      </span>
      <span className="truncate">
        <span className="sr-only">Signed in as </span>
        {operator}
      </span>
    </span>
  );
}

export function DeskHeader({ mode, home = "replay" }: Props) {
  const brand = (
    <>
      <b className="rounded-md bg-mint px-2 py-0.5 text-xl leading-tight font-bold tracking-tight text-ink">
        FMS
      </b>
      <span className="text-sm font-semibold tracking-wide">Operator desk</span>
    </>
  );
  const brandClass = "inline-flex items-center gap-3 text-white no-underline";
  return (
    <header className="desk-gutter flex min-h-14 flex-wrap items-center justify-between gap-2 bg-ink py-2 text-white print:hidden">
      {home === "none" ? (
        <span className={brandClass}>{brand}</span>
      ) : home === "root" ? (
        <a className={brandClass} href="/">
          {brand}
        </a>
      ) : (
        <Link className={brandClass} href="/">
          {brand}
        </Link>
      )}
      <span className="flex flex-wrap items-center gap-2">
        {mode && (
          <span className="rounded-full border border-white/30 px-3 py-1 text-xs font-medium tracking-wide text-white">
            {mode}
          </span>
        )}
        <SignedIn />
      </span>
    </header>
  );
}
