import { Fragment, useEffect, useRef, useState } from "react";
import { address, Link, nodeUrl, useLocation } from "./navigation";
import { Outcome, type Schema, time, useRead } from "./read";
import { replayHref } from "./replay-navigation";

const seconds = new Intl.NumberFormat("en-GB", { maximumFractionDigits: 9 });

const receiptLabels: Record<string, string> = {
  submission: "Submission prepared",
  accepted: "HTTP 202 · accepted",
  preliminary: "Preliminary acceptance",
  "reported-success": "Peer reported success",
  "reported-failure": "Peer reported refusal",
  unresolved: "Outcome unresolved",
  withheld: "Withheld before sending",
};

const share = (v: unknown) => `${Math.round(Number(v) * 100)}%`;

function recordLabel(
  r: Schema["Record"],
  incident: Schema["Incident"],
  shadow: boolean,
  development: boolean,
) {
  const e = r.event;
  if (development && e.type === "command") return "Limit prepared";
  if (development && e.type === "release") return "Release prepared";
  if (shadow && e.type === "command") return Number(e.attempt) > 1 ? "Retry proposed" : "Limit proposed";
  if (shadow && e.type === "release") return "Release proposed";
  if (e.type === "development-feeder-tick") return "Synthetic transformer observation";
  if (e.type === "development-msb-receipt")
    return `${e.release ? "Release" : "Limit"} · ${receiptLabels[String(e.stage)] ?? "MSB receipt"}`;
  if (e.type === "dispatch")
    return `${e.release ? "Release" : "Limit"} · ${receiptLabels[String(e.stage)] ?? "MSB receipt"} · attempt ${e.attempt}`;
  if (e.type === "transition") return `${e.from} → ${e.to}`;
  if (e.type === "alarm" && e.alarm === "not-determinable")
    return `Not determinable · ${share(e.share)} of ${share(e.required)} metered`;
  if (e.type === "alarm" && e.alarm === "determinable")
    return `Determinable again · ${share(e.share)} metered`;
  if (e.type === "command")
    return r.seq === incident.closed
      ? "Superseded by a new limit"
      : Number(e.attempt) > 1
        ? "Retry recorded"
        : "Limit recorded";
  const labels: Record<string, string> = {
    release: "Release recorded",
    alarm: "Operator alarm",
    rejected: "Observation rejected",
    "ignored-ack": "Acknowledgement ignored",
  };
  return labels[e.type] ?? e.type;
}
function SourceReadings({ rows }: { rows: Schema["SourceRow"][] }) {
  return (
    <dl className="source-readings">
      {rows.map((row) => (
        <div key={row.id}>
          <dt>
            {row.reading.kind === "connection"
              ? `Premises ${row.reading.connection}`
              : `Grid asset ${row.reading.asset}`}{" "}
            · {row.reading.total} kW
          </dt>
          <dd>
            Row {row.id} · {row.source} · measured {time(row.at)} · received {time(row.arrived_at)}
          </dd>
        </div>
      ))}
    </dl>
  );
}

/** "Why this limit?": the limit's derivation, read from its evidence record only when opened. */
function WhyThisLimit({ incident }: { incident: string }) {
  const [open, setOpen] = useState(false);
  const { data, error, retry } = useRead<Schema["Explanation"]>(
    open ? `/api/v1/incidents/${encodeURIComponent(incident)}/explanation` : null,
  );
  return (
    <details className="why-limit" onToggle={(event) => setOpen(event.currentTarget.open)}>
      <summary>Why this limit?</summary>
      {open && !data && !error && <p role="status">Reading the evidence record…</p>}
      {error && (
        <p role="alert">
          {error}{" "}
          <button type="button" onClick={retry}>
            Retry
          </button>
        </p>
      )}
      {data && (
        <>
          <ol>
            {data.en.map((sentence) => (
              <li key={sentence}>{sentence}</li>
            ))}
          </ol>
          <p className="why-limit-source">
            Read from evidence record{data.sequence !== null ? ` #${data.sequence}` : ""}, not computed.
          </p>
        </>
      )}
    </details>
  );
}

export function Investigation({
  detail,
  q,
  offset,
  evidence,
  selected,
}: {
  detail: Schema["IncidentDetail"];
  q: string;
  offset: number;
  evidence: number;
  selected: boolean;
}) {
  const { incident: i, command: c, records } = detail;
  const shadow = Boolean(detail.source.input_sha256);
  const limitReceipt = detail.development_receipts.find((receipt) => receipt.operation === "limit");
  const { hash } = useLocation();
  const heading = useRef<HTMLHeadingElement>(null);
  const [copied, setCopied] = useState("");
  useEffect(() => {
    if (!selected) return;
    const record = document.getElementById(hash.slice(1));
    if (record) record.focus();
    else heading.current?.focus({ preventScroll: true });
  }, [selected, hash]);
  function evidencePage(page: number) {
    return address(i.id, q, offset, page, detail.source);
  }
  function recordLink(owner: string, page: number, seq: number) {
    const destination = address(owner, q, offset, page, detail.source);
    return `${destination}#record-${seq}`;
  }
  async function copy() {
    const url = new URL(replayHref(address(i.id, "", 0, evidence, detail.source)), window.location.origin);
    if (records.some((record) => hash === `#record-${record.seq}`)) url.hash = hash;
    try {
      await navigator.clipboard.writeText(url.href);
      setCopied("Link copied");
    } catch {
      setCopied(url.href);
    }
  }
  return (
    <article className="investigation" aria-labelledby="incident-heading">
      <div className="actions">
        <Link className="back" href={address(undefined, q, offset, 0, detail.source)}>
          ← Incident register
        </Link>
        <span>Evidence review</span>
        <button type="button" onClick={copy}>
          Copy link
        </button>
      </div>
      {copied && (
        <p role="status" className="copy-status">
          {copied}
        </p>
      )}
      <header className="detail-head">
        <div className="eyebrow">{i.subject}</div>
        <h2 id="incident-heading" ref={heading} tabIndex={-1}>
          {i.title}
        </h2>
        <div className="meta">
          <Outcome outcome={i.outcome} />
          <time dateTime={i.opened_at}>Opened {time(i.opened_at)}</time>
        </div>
      </header>
      {detail.development_receipts.length > 0 && (
        <section aria-label="Development MSB exchange">
          <h3>Development MSB exchange</h3>
          <dl className="facts">
            {detail.development_receipts.map((r) => (
              <Fragment key={r.operation}>
                <dt>{r.operation === "release" ? "Release" : "Limit"}</dt>
                <dd>
                  <Link href={`${evidencePage(r.offset)}#record-${r.seq}`}>
                    {receiptLabels[r.stage]} · #{r.seq}
                  </Link>
                  <small className="order-reference">
                    Order ID <code>{r.order_reference}</code>
                  </small>
                  {r.unresolved_reason && <p>{r.unresolved_reason}</p>}
                </dd>
              </Fragment>
            ))}
          </dl>
          {limitReceipt?.peer_certificate_sha256 && (
            <details>
              <summary>Mutual TLS · configured MSB certificate</summary>
              <p>Expected leaf certificate SHA-256</p>
              <code className="peer-fingerprint">{limitReceipt.peer_certificate_sha256}</code>
            </details>
          )}
          {limitReceipt?.issue_checked_at && c && (
            <dl className="facts">
              <dt>{c.cause === "operator" ? "Operator decision" : "Grid result available"}</dt>
              <dd>
                <time dateTime={c.decided_at}>{time(c.decided_at)}</time>
              </dd>
              <dt>First-issue check</dt>
              <dd>
                <time dateTime={limitReceipt.issue_checked_at}>{time(limitReceipt.issue_checked_at)}</time>
              </dd>
              {limitReceipt.decision_age_seconds !== null && (
                <>
                  <dt>Decision age at check</dt>
                  <dd>{seconds.format(limitReceipt.decision_age_seconds)} s · 300 s maximum</dd>
                </>
              )}
            </dl>
          )}
          {limitReceipt?.withheld_reason && <p>{limitReceipt.withheld_reason}</p>}
          <p>Synthetic exchange · equipment power was not measured.</p>
        </section>
      )}
      {detail.dispatch.length > 0 && <Dispatch detail={detail} page={evidencePage} />}
      {detail.feeder_response && (
        <section aria-label="Feeder response">
          <h3>Feeder response</h3>
          <p>
            Synthetic transformer readings across this control sequence. Each MSB reply belongs to its own
            order.
          </p>
          <ol className="feeder-response">
            {detail.feeder_response.ticks.map((tick) => {
              const { seq, offset: page } = tick;
              const kw = tick.total_kw;
              const state =
                kw === null ? "Effect unknown" : kw > tick.rating_kw ? "Above rating" : "Within rating";
              const root = detail.feeder_response?.incident ?? i.id;
              return (
                <li key={seq}>
                  <div className="response-reading">
                    <strong>{kw === null ? "No fresh reading" : `${kw} kW`}</strong>
                    {kw !== null && tick.rating_kw > 0 && (
                      <div aria-hidden="true" className="response-scale">
                        <progress
                          className={kw > tick.rating_kw ? "over-rating" : ""}
                          value={kw}
                          max={2 * tick.rating_kw}
                        />
                      </div>
                    )}
                    <span className="response-caption">
                      {tick.asset} · {tick.rating_kw} kW rating
                    </span>
                  </div>
                  <div className="response-detail">
                    <strong>{state}</strong>
                    {tick.targets.map(
                      ({
                        connection,
                        incident,
                        decision,
                        floor_kw: floor,
                        resource,
                        peer_receipt: receipt,
                      }) => (
                        <div className="response-target" key={connection}>
                          {tick.targets.length > 1 && (
                            <div>
                              {incident && incident !== i.id ? (
                                <Link href={address(incident, q, offset, 0, detail.source)}>
                                  {connection}
                                </Link>
                              ) : (
                                <strong>{connection}</strong>
                              )}
                              {resource && <small>{resource}</small>}
                            </div>
                          )}
                          <span>
                            {decision.kind === "limit"
                              ? `Engine ceiling · ${decision.kw} kW`
                              : decision.kind === "release"
                                ? "Engine released the ceiling"
                                : "No new order"}
                          </span>
                          {tick.targets.length > 1 && floor !== null && (
                            <small>Protected floor · {floor} kW</small>
                          )}
                          {receipt && (
                            <Link href={recordLink(receipt.incident, receipt.offset, receipt.seq)}>
                              {receiptLabels[receipt.stage]} · #{receipt.seq}
                            </Link>
                          )}
                          {receipt?.refusal_reason && <small>MSB reason · {receipt.refusal_reason}</small>}
                        </div>
                      ),
                    )}
                    <small className="response-caption">
                      {tick.source} ·{" "}
                      <Link href={recordLink(root, page, seq)}>
                        <time dateTime={tick.tick_at}>{time(tick.tick_at)}</time> · #{seq}
                      </Link>
                    </small>
                  </div>
                </li>
              );
            })}
          </ol>
        </section>
      )}
      {c && (
        <section aria-label="Command evidence">
          <div className="power">
            <div>
              {shadow || limitReceipt?.stage === "withheld"
                ? "Proposed limit"
                : limitReceipt || c.confirmation
                  ? "Requested limit"
                  : "Recorded limit"}
              <strong>
                {c.limit_kw} <small>kW</small>
              </strong>
            </div>
            <div>
              Protected floor
              <strong>
                {c.floor_kw} <small>kW</small>
              </strong>
            </div>
          </div>
          <dl className="facts">
            <dt>Recorded acknowledgement</dt>
            <dd>
              {c.confirmation ? (
                <Link href={`${evidencePage(c.confirmation.offset)}#record-${c.confirmation.seq}`}>
                  {time(c.confirmation.at)} · #{c.confirmation.seq}
                </Link>
              ) : shadow ? (
                "Offline proposal · no field response"
              ) : (
                "No acknowledgement recorded"
              )}
            </dd>
            {c.assignment && (
              <>
                <dt>Electrical connection</dt>
                <dd>
                  {detail.source.has_feeder_model ? (
                    <Link
                      href={`/master-data?${new URLSearchParams({
                        premises: c.assignment.premises,
                        head: detail.source.head,
                        input: detail.source.input_sha256 ?? "log",
                      })}`}
                    >
                      Inspect premises {c.assignment.premises}
                    </Link>
                  ) : (
                    c.assignment.premises
                  )}
                </dd>
                <dt>Control target</dt>
                <dd>
                  {c.target} · {c.assignment.mode === "ems" ? "EMS" : "Direct"}
                </dd>
                {c.assignment.resource && (
                  <>
                    <dt>Market resource</dt>
                    <dd>{c.assignment.resource}</dd>
                  </>
                )}
                <dt>Controlled units</dt>
                <dd>{c.assignment.units.map((u) => u.id).join(", ")}</dd>
                <dt>Floor calculation</dt>
                <dd>{c.assignment.calculation}</dd>
              </>
            )}
            <dt>Trigger</dt>
            <dd>
              {c.constraint_kind === "voltage"
                ? `${c.cause} · Voltage constraint`
                : `${c.cause} · ${c.asset}`}
            </dd>
            {c.constraint_kind === "voltage" && (
              <>
                <dt>Voltage node</dt>
                <dd>
                  {c.voltage_node && detail.source.has_feeder_model ? (
                    <Link href={nodeUrl(c.voltage_node, detail.source)}>
                      Locate {c.voltage_node} on the feeder →
                    </Link>
                  ) : (
                    (c.voltage_node ?? "Node unrecorded")
                  )}
                </dd>
              </>
            )}
            {c.cause === "operator" ? (
              <>
                <dt>Operator request</dt>
                <dd>{c.threshold} kW</dd>
              </>
            ) : (
              <>
                <dt>{c.constraint_kind === "voltage" ? "Estimated voltage" : "Estimated load"}</dt>
                <dd>
                  {c.estimate.toFixed(3)} ± {c.sd.toFixed(3)} {c.unit} (1 SD)
                </dd>
                <dt>Decision threshold</dt>
                <dd>
                  {c.threshold} {c.unit}
                </dd>
              </>
            )}
            <dt>Rule set</dt>
            <dd>{c.rule_set}</dd>
            <dt>Valid until</dt>
            <dd>
              {time(c.valid_until)}
              {c.expiry_inferred && " · expiry inferred"}
            </dd>
          </dl>
          <WhyThisLimit incident={i.id} />
          {c.input_rows && c.input_rows.length > 0 && (
            <details>
              <summary>Source readings ({c.input_rows.length})</summary>
              <SourceReadings rows={c.input_rows} />
            </details>
          )}
        </section>
      )}
      {detail.rejection && (
        <section aria-label="Rejected reading">
          <h3>Why the reading was rejected</h3>
          <p>{detail.rejection.explanation}</p>
          {detail.rejection.row && <SourceReadings rows={[detail.rejection.row]} />}
        </section>
      )}
      <p className="closure">
        {i.closed !== null
          ? `Closure recorded at #${i.closed}`
          : ["Rejected observation", "Operator notice"].includes(i.title)
            ? "Point observation"
            : "No closure recorded at replay end"}{" "}
        · <Link href={address(undefined, i.subject)}>Find incidents for {i.subject}</Link>
      </p>
      <h3>Evidence timeline</h3>
      <ol className="timeline">
        {records.map((r) => (
          <li key={r.hash}>
            <div>
              <strong>{recordLabel(r, i, shadow, Boolean(limitReceipt))}</strong>
              <span className="seq">#{r.seq}</span>
            </div>
            <time dateTime={r.at}>{time(r.at)}</time>
            <div className="record-link">
              <Link
                id={`record-${r.seq}`}
                aria-expanded={hash === `#record-${r.seq}`}
                href={evidencePage(evidence) + (hash === `#record-${r.seq}` ? "" : `#record-${r.seq}`)}
              >
                Original evidence
              </Link>
            </div>
            {hash === `#record-${r.seq}` && <pre>{JSON.stringify(r, null, 2)}</pre>}
          </li>
        ))}
      </ol>
      <nav aria-label="Evidence pages">
        {evidence > 0 && <Link href={evidencePage(Math.max(0, evidence - 25))}>← Earlier records</Link>}{" "}
        {detail.next_offset !== null && <Link href={evidencePage(detail.next_offset)}>Later records →</Link>}
      </nav>
    </article>
  );
}

/** What the commissioned MSB did with the order, and how long each step took (Ziff. 4.2). */
function Dispatch({ detail, page }: { detail: Schema["IncidentDetail"]; page: (offset: number) => string }) {
  const issue = detail.dispatch.find(
    (r) => r.operation === "limit" && r.issue_seconds !== null,
  )?.issue_seconds;
  const answer = detail.dispatch.find(
    (r) => r.operation === "limit" && r.answer_seconds !== null,
  )?.answer_seconds;
  return (
    <section aria-label="MSB dispatch">
      <h3>MSB dispatch</h3>
      {(issue != null || answer != null) && (
        <dl className="facts">
          {issue != null && (
            <>
              <dt>Grid result → first issue</dt>
              <dd className={issue > 300 ? "over-limit" : undefined}>
                {seconds.format(issue)} s · 300 s maximum (Ziff. 4.2)
              </dd>
            </>
          )}
          {answer != null && (
            <>
              <dt>First issue → settled answer</dt>
              <dd>{seconds.format(answer)} s</dd>
            </>
          )}
        </dl>
      )}
      <ol className="dispatch-receipts">
        {detail.dispatch.map((r) => (
          <li key={r.seq}>
            <Link href={`${page(r.offset)}#record-${r.seq}`}>
              {r.operation === "release" ? "Release" : "Limit"} · {receiptLabels[r.stage] ?? r.stage} ·
              attempt {r.attempt} · #{r.seq}
            </Link>{" "}
            <time dateTime={r.observed_at}>{time(r.observed_at)}</time>
            {r.detail && <p>{r.detail}</p>}
          </li>
        ))}
      </ol>
      <small className="order-reference">
        Order ID <code>{detail.dispatch[0]?.order_reference}</code>
      </small>
    </section>
  );
}
