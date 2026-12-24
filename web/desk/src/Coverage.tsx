import { useState } from "react";
import { number } from "./format";
import { type Schema, useRead } from "./read";
import { Disclosure, Failure, Loading, Panel, Time } from "./ui";
import { t } from "./words";

/** Which observations the estimate used, per premises. Withheld if it belongs to another replay. */
export function Coverage({ digest, head }: { digest: string; head: string }) {
  const [open, setOpen] = useState(false);
  const { data, problem, retry } = useRead<Schema["ReplayCoverage"]>("/api/v1/replay/coverage");
  const changed = data && (data.input_sha256 !== digest || data.evidence_head !== head);
  const counts = data && !changed ? data : undefined;
  const evaluated = counts ? counts.ticks - counts.inactive_ticks : 0;
  const cell = "border-b border-separator px-2 py-1.5 text-right";
  return (
    <Panel className="no-print py-2.5">
      <Disclosure
        onToggle={(event) => setOpen(event.currentTarget.open)}
        summary={
          <>
            {t.coverage.title}
            {counts && (
              <span className="ml-3 font-normal text-text-2">
                {!evaluated
                  ? t.coverage.noneEvaluated
                  : counts.ticks_with_unobserved === 0
                    ? t.coverage.full
                    : t.coverage.gaps(number(counts.ticks_with_unobserved), number(evaluated))}
              </span>
            )}
          </>
        }
      >
        {open && (
          <div className="grid gap-3">
            {problem && <Failure what={t.states.coverageFailed} problem={problem} onRetry={retry} />}
            {changed && (
              <Failure what={t.coverage.otherReplay}>
                <a href="/">{t.coverage.reload}</a>
              </Failure>
            )}
            {!data && !problem && <Loading />}
            {counts && (
              <>
                <p>
                  {t.coverage.help}
                  {counts.inactive_ticks > 0 && ` ${t.coverage.inactive(number(counts.inactive_ticks))}`}
                </p>
                <p className="text-callout text-text-2">
                  <Time at={counts.first_tick_at} /> – <Time at={counts.last_tick_at} />
                </p>
                {/* biome-ignore lint/a11y/noNoninteractiveTabindex: The table scrolls inside its own box by keyboard. */}
                <section className="overflow-x-auto" tabIndex={0} aria-label={t.coverage.table}>
                  <table className="w-full border-collapse">
                    <caption className="pb-1 text-left font-semibold">{t.coverage.caption}</caption>
                    <thead>
                      <tr className="text-callout text-text-2">
                        <th scope="col" className={`${cell} text-left`}>
                          {t.coverage.premises}
                        </th>
                        <th scope="col" className={cell}>
                          {t.coverage.direct}
                        </th>
                        <th scope="col" className={cell}>
                          {t.coverage.upstream}
                        </th>
                        <th scope="col" className={cell}>
                          {t.coverage.unobserved}
                        </th>
                        <th scope="col" className={`${cell} text-left`}>
                          {t.coverage.first}
                        </th>
                      </tr>
                    </thead>
                    <tbody>
                      {Object.entries(counts.premises)
                        .sort(([a, x], [b, y]) => y.unobserved - x.unobserved || a.localeCompare(b))
                        .map(([id, row]) => (
                          <tr key={id}>
                            <th scope="row" className={`${cell} text-left font-semibold`}>
                              {id}
                            </th>
                            <td className={cell}>{number(row.measured)}</td>
                            <td className={cell}>{number(row.reconciled)}</td>
                            <td className={cell}>{number(row.unobserved)}</td>
                            <td className={`${cell} text-left`}>
                              {row.first_unobserved ? (
                                <>
                                  #{row.first_unobserved.number} · <Time at={row.first_unobserved.at} />
                                </>
                              ) : (
                                t.states.none
                              )}
                            </td>
                          </tr>
                        ))}
                    </tbody>
                  </table>
                </section>
              </>
            )}
          </div>
        )}
      </Disclosure>
    </Panel>
  );
}
