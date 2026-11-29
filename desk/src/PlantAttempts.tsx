import { useEffect, useRef } from "react";
import { caseAddress } from "./PlantDirectory";
import { type Schema, useRead } from "./read";

export const outcomes = {
  measured_response: "Measured response",
  no_measured_response: "No measured response",
  incomplete: "Incomplete evidence",
};
export const purposes = { annual_check: "Annual check", retest: "Retest" };
export const dispatchTime = new Intl.DateTimeFormat("en-GB", {
  dateStyle: "medium",
  timeStyle: "medium",
  timeZone: "UTC",
});

export function AttemptHistory({ plant, url }: { plant: string; url: URL }) {
  const result = useRead<Schema["PlantAttemptHistory"]>(
    `/api/v1/plant-attempts?${new URLSearchParams({ plant })}`,
  );
  const history = result.data;
  const rows = useRef<HTMLOListElement>(null);
  useEffect(() => {
    if (!history || history.plant.id !== plant) return;
    const id = window.history.state?.attemptReturn;
    if (!id) return;
    const row = Array.from(rows.current?.querySelectorAll("a") ?? []).find(
      (link) => link.dataset.attempt === id,
    );
    if (row) {
      row.focus();
      window.history.replaceState(null, "");
    }
  }, [history, plant]);
  if (result.error || (history && history.plant.id !== plant))
    return (
      <div className="handoff-error">
        <h1>Attempt history unavailable</h1>
        <p role="alert">The recorded attempts for {plant} could not be verified.</p>
        <button type="button" onClick={result.retry}>
          Retry history
        </button>
      </div>
    );
  if (!history) return <p role="status">Loading plant attempts…</p>;
  return (
    <section className="plant-history" aria-labelledby="history-title">
      <div className="plant-mast">
        <div>
          <p className="eyebrow">Steuerbarkeitscheck · attempt history</p>
          <h1 id="history-title">{history.plant.name}</h1>
          <p>
            {history.plant.kind === "generation" ? "Generating plant" : "Storage plant"} · {plant}
          </p>
        </div>
      </div>
      <div className="plant-history-heading">
        <h2>
          {history.attempts.length} recorded {history.attempts.length === 1 ? "attempt" : "attempts"}
        </h2>
        <small className="plant-history-order">Newest first</small>
      </div>
      <ol ref={rows} aria-label="Recorded attempts">
        {history.attempts.map((entry) => (
          <li key={entry.id}>
            <a
              data-attempt={entry.id}
              href={caseAddress(plant, { attempt: entry.id, digest: entry.input_sha256, context: url })}
              onClick={(e) => {
                if (!e.button && !e.metaKey && !e.altKey && !e.ctrlKey && !e.shiftKey)
                  window.history.replaceState({ attemptReturn: entry.id }, "");
              }}
            >
              <span className="plant-attempt-identity">
                <strong>{purposes[entry.purpose]}</strong>
                <time dateTime={entry.dispatched_at}>
                  {dispatchTime.format(new Date(entry.dispatched_at))} UTC
                </time>
                <small>{entry.id}</small>
                {entry.work_order && <small>Work order · {entry.work_order}</small>}
              </span>
              <span className="plant-attempt-outcomes">
                <strong>{outcomes[entry.response]}</strong>
                <small>
                  Feed-in retrieval · {entry.retrieval_status === "retrieved" ? "Retrieved" : "Unavailable"}
                </small>
              </span>
              <span aria-hidden="true">→</span>
            </a>
          </li>
        ))}
      </ol>
    </section>
  );
}
