import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { createRoot } from "react-dom/client";
import { ControlProfile } from "./ControlProfile";
import { Coverage } from "./Coverage";
import { DeskHeader } from "./DeskHeader";
import { Activity, Configuration, Determinability, MasterData, MissingModel } from "./Feeder";
import { Investigation } from "./Investigation";
import { Network } from "./Network";
import {
  address,
  Link,
  navigate,
  sameFeederSnapshot,
  sameSnapshot,
  snapshotPin,
  useLocation,
} from "./navigation";
import { PlantCheck } from "./PlantCheck";
import { PlantDirectory } from "./PlantDirectory";
import { age, Outcome, type Schema, time, useRead } from "./read";
import { useDeskTitle } from "./replay-navigation";
import { Stations } from "./Stations";
import { Telemetry } from "./Telemetry";
import { Trends } from "./Trends";
import "./style.css";

const singlePane = window.matchMedia("(max-width: 48rem)");
function subscribeLayout(update: () => void) {
  singlePane.addEventListener("change", update);
  return () => singlePane.removeEventListener("change", update);
}

function pageOffset(raw: string | null) {
  const offset = Number(raw);
  return Number.isSafeInteger(offset) && offset > 0 ? offset : 0;
}

function incidentId(path: string) {
  const segment = path.split("/")[2];
  if (!segment) return undefined;
  try {
    return decodeURIComponent(segment);
  } catch {
    return segment;
  }
}

function Search({ href }: { href: string }) {
  const [value, setValue] = useState(() => new URL(href).searchParams.get("q") ?? "");
  useEffect(() => {
    setValue(new URL(href).searchParams.get("q") ?? "");
  }, [href]);
  return (
    <search>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          setValue(value.trim());
          navigate(address(undefined, value.trim()));
        }}
      >
        <label htmlFor="query">Search incidents</label>
        <div className="flex items-stretch gap-2 [&_input]:flex-1 [&_button]:shrink-0">
          <input
            id="query"
            type="search"
            placeholder="Connection, voltage node or outcome"
            value={value}
            onChange={(e) => setValue(e.target.value)}
          />
          <button type="submit">Search</button>
        </div>
      </form>
    </search>
  );
}
function App() {
  const url = useLocation();
  if (url.pathname === "/plants") return <PlantDirectory url={url} />;
  if (url.pathname === "/plant-check") return <PlantCheck url={url} />;
  if (url.pathname === "/telemetry") return <Telemetry />;
  if (url.pathname === "/control-profile") return <ControlProfile />;
  return url.pathname === "/stations" ? <Stations url={url} /> : <Workspace url={url} />;
}

function Workspace({ url }: { url: URL }) {
  const pin = snapshotPin(url.searchParams);
  const q = url.searchParams.get("q") ?? "";
  const offset = pageOffset(url.searchParams.get("offset"));
  const evidence = pageOffset(url.searchParams.get("evidence"));
  const section =
    url.pathname === "/master-data"
      ? "master"
      : url.pathname === "/configuration"
        ? "config"
        : url.pathname.startsWith("/incidents") ||
            (url.pathname === "/" && (url.searchParams.has("q") || url.searchParams.has("offset")))
          ? "incidents"
          : "network";
  const register = section === "incidents";
  const id = register ? incidentId(url.pathname) : undefined;
  const showPreview = useSyncExternalStore(subscribeLayout, () => !singlePane.matches);
  const feeder = useRead<Schema["FeederView"]>(register ? null : "/api/v1/feeder");
  const list = useRead<Schema["IncidentPage"]>(
    register ? `/api/v1/incidents?${new URLSearchParams({ q, offset: String(offset) })}` : null,
  );
  const current = id ?? (showPreview ? list.data?.items[0]?.id : undefined);
  const detail = useRead<Schema["IncidentDetail"]>(
    current ? `/api/v1/incidents/${encodeURIComponent(current)}?offset=${evidence}` : null,
  );
  const source = register ? (list.data?.source ?? detail.data?.source) : feeder.data?.source;
  const snapshotAt = source?.last_tick_at ?? source?.last_event;
  const commissioning = source?.commissioning_only;
  const lastSelected = useRef<{ id: string; q: string; offset: number } | undefined>(undefined);
  useEffect(() => {
    if (id) {
      lastSelected.current = { id, q, offset };
    } else if (!register) {
      lastSelected.current = undefined;
    } else if (list.data && lastSelected.current) {
      const previous = lastSelected.current;
      if (previous.q === q && previous.offset === offset) {
        const row = document.getElementById(`row-${previous.id}`);
        (row ?? document.getElementById("register-title"))?.focus();
      }
      lastSelected.current = undefined;
    }
  }, [id, q, offset, register, list.data]);
  const registerSource = list.data?.source;
  const incidentSource = detail.data?.source;
  const mixed = registerSource && incidentSource && !sameFeederSnapshot(registerSource, incidentSource);
  const wrongIncident = detail.data && current !== detail.data.incident.id;
  const mismatch = pin && pin !== "invalid" && source && !sameSnapshot(pin, source);
  const selected = url.searchParams.getAll("feeder");
  const selectionRead = register ? list : feeder;
  const invalidSelection = selected.length > 1 || selected[0] === "";
  const sectionTitle =
    section === "master"
      ? "Master data"
      : section === "config"
        ? "Configuration"
        : register
          ? id
            ? "Incident evidence"
            : "Incident register"
          : "Network overview";
  const scopeVerified =
    source &&
    !invalidSelection &&
    (!selected.length || selected[0] === source.feeder) &&
    pin !== "invalid" &&
    !mismatch &&
    !mixed &&
    !wrongIncident;
  useDeskTitle(sectionTitle, scopeVerified ? source.feeder : undefined);
  if (selected.length && (invalidSelection || !source || selected[0] !== source.feeder)) {
    return (
      <main className="handoff-error">
        <h1>
          {invalidSelection
            ? "Invalid feeder selection"
            : source
              ? "Feeder selection mismatch"
              : "Verifying feeder"}
        </h1>
        {invalidSelection ? (
          <p role="alert">Open one feeder from the station directory.</p>
        ) : source ? (
          <p role="alert">
            You selected <strong>{selected.join(", ")}</strong>. This desk has loaded{" "}
            <strong>{source.feeder}</strong>. Return to the directory and check the assignment.
          </p>
        ) : selectionRead.error ? (
          <p role="alert">
            {selectionRead.error}{" "}
            <button type="button" onClick={selectionRead.retry}>
              Retry
            </button>
          </p>
        ) : (
          <p role="status">Checking the selected feeder against the replay.</p>
        )}
        {(invalidSelection || source || selectionRead.error) && window.history.length > 1 && (
          <button type="button" onClick={() => window.history.back()}>
            Go back
          </button>
        )}
      </main>
    );
  }
  if (pin === "invalid" || mismatch || mixed || wrongIncident) {
    return (
      <main className="handoff-error">
        <p className="eyebrow">Evidence handoff</p>
        <h1>{pin === "invalid" ? "Incomplete snapshot link" : "The replay has changed"}</h1>
        <p role="alert">
          {pin === "invalid"
            ? "Ask the sender to copy the incident link again."
            : mixed || wrongIncident
              ? "The incident and register could not be verified together. Reload the current register to start a new investigation."
              : pin && source && pin.head === source.head
                ? "The evidence head matches, but the feeder export differs. Open the original input to inspect this handoff."
                : "Open the original replay at this address to inspect the shared evidence."}
        </p>
        {pin && pin !== "invalid" && (
          <dl className="snapshot-identity">
            <dt>Requested evidence head</dt>
            <dd>{pin.head}</dd>
            {source && source.head !== pin.head && (
              <>
                <dt>Loaded evidence head</dt>
                <dd>{source.head}</dd>
              </>
            )}
            {pin.input_sha256 && (
              <>
                <dt>Requested feeder export</dt>
                <dd>{pin.input_sha256}</dd>
              </>
            )}
            {source?.input_sha256 && pin.input_sha256 !== source.input_sha256 && (
              <>
                <dt>Loaded feeder export</dt>
                <dd>{source.input_sha256}</dd>
              </>
            )}
          </dl>
        )}
        <div className="handoff-actions">
          {pin !== "invalid" && (
            <button type="button" onClick={() => window.location.reload()}>
              Recheck snapshot
            </button>
          )}
          <a href="/incidents">Open current incident register</a>
        </div>
      </main>
    );
  }
  return (
    <>
      <a className="skip" href="#workspace">
        {register ? "Skip to incidents" : "Skip to workspace"}
      </a>
      <DeskHeader mode={source?.source_mode ?? "Feeder replay"} />
      <nav aria-label="Operator workspace" className="workspace-nav desk-gutter">
        {source?.has_station_directory && <Link href="/stations">Station directory</Link>}
        {(
          [
            ["network", "/", "Network overview"],
            ["master", "/master-data", "Master data"],
            ["config", "/configuration", "Configuration"],
            ["incidents", "/incidents", "Incidents"],
            ["profile", "/control-profile", "OpenADR rehearsal"],
          ] as const
        )
          .filter(([key]) => !commissioning || (key !== "incidents" && key !== "profile"))
          .map(([key, href, label]) => (
            <Link key={key} href={href} aria-current={section === key ? "page" : undefined}>
              {label}
            </Link>
          ))}
        {source?.has_plant_reviews && (
          <Link href="/plants" state={{ focusPlantSearch: true }}>
            Plant reviews
          </Link>
        )}
      </nav>
      <main id="workspace" tabIndex={-1} className={id ? "selected" : ""}>
        <section className="overview" aria-label="Feeder overview">
          <div>
            <p className="eyebrow">
              {section === "network" ? "Network overview" : register ? "Incident review" : source?.feeder}
            </p>
            <h1>
              {section === "master"
                ? "Master data"
                : section === "config"
                  ? "Configuration"
                  : (source?.feeder ?? "Feeder")}
            </h1>
            <p>
              {snapshotAt ? (
                <>
                  {source?.last_tick_at ? "Last decision tick" : "Last evidence record"} ·{" "}
                  <time dateTime={snapshotAt}>{time(snapshotAt)}</time> · {age(snapshotAt)}
                </>
              ) : commissioning ? (
                "Equipment and operating ratings from the commissioned feeder model."
              ) : (
                "No recorded event time"
              )}
            </p>
            {!commissioning && <small>Replay snapshot · live grid status unavailable</small>}
            {section === "network" && source && !commissioning && (
              <a className="trend-jump" href="#trend-title">
                View active power trend ↓
              </a>
            )}
          </div>
          {section === "network" && feeder.data?.model ? (
            <dl className="metrics">
              <div>
                <dt>
                  <Link href="/master-data">Premises</Link>
                </dt>
                <dd>{feeder.data.model.premises_count}</dd>
              </div>
              <div>
                <dt>Installed devices</dt>
                <dd>{feeder.data.model.device_count}</dd>
              </div>
            </dl>
          ) : (
            source &&
            (register || section === "network") && (
              <dl className="metrics">
                <div>
                  <dt>Open conditions</dt>
                  <dd>{source.open_conditions}</dd>
                </div>
                <div>
                  <dt>
                    <Link href="/incidents">Incidents</Link>
                  </dt>
                  <dd>{source.incident_count}</dd>
                </div>
              </dl>
            )
          )}
        </section>
        {!register &&
          (feeder.error ? (
            <p role="alert">
              {feeder.error}{" "}
              <button type="button" onClick={feeder.retry}>
                Retry
              </button>
            </p>
          ) : !feeder.data ? (
            <p role="status">Loading feeder…</p>
          ) : section === "config" ? (
            <Configuration view={feeder.data} />
          ) : !feeder.data.model ? (
            <MissingModel />
          ) : section === "master" ? (
            <MasterData
              key={url.search}
              model={feeder.data.model}
              source={feeder.data.source}
              params={url.searchParams}
            />
          ) : (
            <Network model={feeder.data.model} node={url.searchParams.get("node")} />
          ))}
        {section === "network" && feeder.data && !commissioning && (
          <>
            <Trends
              key={`${feeder.data.source.head}/${feeder.data.source.input_sha256}`}
              feeder={feeder.data.source.feeder}
              head={feeder.data.source.head}
              digest={feeder.data.source.input_sha256 ?? null}
            />
            <Determinability view={feeder.data} />
            <Activity view={feeder.data} />
          </>
        )}
        {(section === "network" || register) && source?.input_sha256 && !commissioning && (
          <Coverage
            key={`${source.input_sha256}/${source.head}`}
            digest={source.input_sha256}
            head={source.head}
          />
        )}
        {register && commissioning && (
          <section className="model-empty">
            <h2>Commissioning model</h2>
            <p>This bundle contains the feeder topology and has no incident records.</p>
            <Link href="/">Inspect the feeder</Link>
          </section>
        )}
        {register && !commissioning && (
          <div className="panes">
            <section className="register" aria-labelledby="register-title">
              <h2 id="register-title" tabIndex={-1}>
                Incident register
              </h2>
              <Search href={url.href} />
              <nav className="filters" aria-label="Filter incidents">
                {[
                  ["", "All"],
                  ["Power limit", "Power limits"],
                  ["Failsafe", "Failsafe"],
                ].map(([term, label]) => (
                  <Link
                    key={label}
                    aria-current={q === term ? "true" : undefined}
                    href={address(undefined, term)}
                  >
                    {label}
                  </Link>
                ))}
              </nav>
              {list.error && !id && (
                <p role="alert">
                  {list.error}{" "}
                  <button type="button" onClick={list.retry}>
                    Retry
                  </button>
                </p>
              )}
              {!list.data && !list.error && <p role="status">Loading register…</p>}
              {list.data && list.data.items.length > 0 && (
                <p className="register-count" role="status">
                  Showing {offset + 1}–{offset + list.data.items.length}
                  {q && <> matching “{q}”</>}
                </p>
              )}
              <ul className="rows">
                {list.data?.items.map((i) => (
                  <li key={i.id}>
                    <Link
                      id={`row-${i.id}`}
                      aria-current={current === i.id ? "true" : undefined}
                      href={address(i.id, q, offset, 0, list.data?.source)}
                    >
                      <div>
                        <strong>{i.title}</strong>
                        <Outcome outcome={i.outcome} />
                      </div>
                      <small>
                        {i.subject} · #{i.opened}
                      </small>
                    </Link>
                  </li>
                ))}
              </ul>
              {list.data?.items.length === 0 && !q && !offset && (
                <p>No incidents were recorded in this replay.</p>
              )}
              {list.data?.items.length === 0 && Boolean(q || offset) && (
                <p>
                  {offset ? (
                    <>
                      This page has no incidents. <Link href={address(undefined, q)}>First page</Link>
                    </>
                  ) : (
                    <>
                      No incidents match this view. <Link href="/incidents">Clear filters</Link>
                    </>
                  )}
                </p>
              )}
              <nav aria-label="Register pages" className="pages">
                {offset > 0 && <Link href={address(undefined, q, Math.max(0, offset - 25))}>← Previous</Link>}{" "}
                {list.data?.next_offset != null && (
                  <Link href={address(undefined, q, list.data.next_offset)}>Next →</Link>
                )}
              </nav>
            </section>
            <div className="detail">
              {detail.data && list.data ? (
                <Investigation
                  key={detail.data.incident.id}
                  detail={detail.data}
                  q={q}
                  offset={offset}
                  evidence={evidence}
                  selected={!!id}
                />
              ) : detail.error || (id && list.error) ? (
                <p role="alert">
                  {detail.error ?? list.error}{" "}
                  <button type="button" onClick={detail.error ? detail.retry : list.retry}>
                    Retry
                  </button>{" "}
                  <Link href={address(undefined, q, offset)}>Incident register</Link>
                </p>
              ) : (
                <p role="status">
                  {current
                    ? "Loading evidence…"
                    : list.data?.items.length === 0
                      ? ""
                      : "Select an incident to review its evidence."}
                </p>
              )}
            </div>
          </div>
        )}
      </main>
      {source && (
        <footer>
          <strong>{source.integrity}</strong>
          {!commissioning && <span>Evidence SHA-256 · {source.head}</span>}
          {source.input_sha256 && <span>Input SHA-256 · {source.input_sha256}</span>}
        </footer>
      )}
    </>
  );
}
const root = document.getElementById("root");
if (root) createRoot(root).render(<App />);
