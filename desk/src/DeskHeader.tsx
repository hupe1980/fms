import { Link } from "./navigation";

type Props = {
  mode?: string;
  home?: "replay" | "root" | "none";
};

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
      {mode && (
        <span className="rounded-full border border-white/30 px-3 py-1 text-xs font-medium tracking-wide text-white">
          {mode}
        </span>
      )}
    </header>
  );
}
