import { useState } from "react";
import { type Schema, time, useRead } from "./read";

export function Coverage({ digest, head }: { digest: string; head: string }) {
  const [open, setOpen] = useState(false);
  const { data, error, retry } = useRead<Schema["ReplayCoverage"]>("/api/v1/replay/coverage");
  const changed = data && (data.input_sha256 !== digest || data.evidence_head !== head);
  const counts = data && !changed ? data : undefined;
  return (
    <details className="coverage" onToggle={(event) => setOpen(event.currentTarget.open)}>
      <summary>
        Observation coverage
        {counts && (
          <span className="coverage-summary">
            {counts.ticks === counts.inactive_ticks
              ? "No evaluated ticks"
              : counts.ticks_with_unobserved === 0
                ? "All evaluated ticks covered"
                : `Gaps at ${counts.ticks_with_unobserved} of ${counts.ticks - counts.inactive_ticks} evaluated ticks`}
          </span>
        )}
      </summary>
      {open && (
        <>
          {error && (
            <p role="alert">
              {error}{" "}
              <button type="button" onClick={retry}>
                Retry
              </button>
            </p>
          )}
          {changed && (
            <p role="alert">
              Observation coverage belongs to a different replay. <a href="/">Reload the workspace</a>
            </p>
          )}
          {!data && !error && <p role="status">Loading coverage…</p>}
          {counts && (
            <>
              <p>
                Counts show which observations the estimator used for each premises.
                {counts.inactive_ticks > 0 && ` Inactive decision ticks: ${counts.inactive_ticks}.`}
              </p>
              <p className="coverage-dates">
                {time(counts.first_tick_at)} – {time(counts.last_tick_at)}
              </p>
              {/* biome-ignore lint/a11y/noNoninteractiveTabindex: Allow keyboard scrolling of the table on narrow screens. */}
              <section className="coverage-scroll" tabIndex={0} aria-label="Observation counts by premises">
                <table>
                  <caption>Decision ticks by electrical premises</caption>
                  <thead>
                    <tr>
                      <th scope="col">Premises</th>
                      <th scope="col">Direct meter</th>
                      <th scope="col">Upstream estimate</th>
                      <th scope="col">Unobserved</th>
                      <th scope="col">First unobserved tick</th>
                    </tr>
                  </thead>
                  <tbody>
                    {Object.entries(counts.premises)
                      .sort(([a, x], [b, y]) => y.unobserved - x.unobserved || a.localeCompare(b))
                      .map(([id, row]) => (
                        <tr key={id}>
                          <th scope="row">{id}</th>
                          <td>{row.measured}</td>
                          <td>{row.reconciled}</td>
                          <td>{row.unobserved}</td>
                          <td>
                            {row.first_unobserved
                              ? `#${row.first_unobserved.number} · ${time(row.first_unobserved.at)}`
                              : "None"}
                          </td>
                        </tr>
                      ))}
                  </tbody>
                </table>
              </section>
            </>
          )}
        </>
      )}
    </details>
  );
}
