// One feeder's pages. Before anything is shown, the service's own identity is checked against
// what the address asks for: the assigned feeder and the pinned evidence.
import type { ReactNode } from "react";
import { Incidents, useIncidents } from "./Incidents";
import { Configuration, MasterData } from "./MasterData";
import { sameSnapshot, snapshotPin } from "./navigation";
import { Overview } from "./Overview";
import { type Schema, useRead } from "./read";
import { type Area, Band, feederAreas, remember, remembered, Shell, SourceFooter } from "./Shell";
import { Button, Facts, Failure, Loading } from "./ui";
import { t } from "./words";

function areaOf(url: URL): Area {
  if (url.pathname === "/master-data") return "master";
  if (url.pathname === "/configuration") return "config";
  const listed = url.searchParams.has("q") || url.searchParams.has("offset");
  return url.pathname.startsWith("/incidents") || (url.pathname === "/" && listed) ? "incidents" : "network";
}

/** The same frame, not a component of its own: a frame replaced would drop the focus. */
const withheld = (title: string, children: ReactNode, areas: Area[] = []) => (
  <Shell areas={areas} title={title} stopped>
    {children}
  </Shell>
);

export function Workspace({ url }: { url: URL }) {
  const area = areaOf(url);
  const register = area === "incidents";
  const feeder = useRead<Schema["FeederView"]>(register ? null : "/api/v1/feeder");
  const incidents = useIncidents(url, register);
  const source = register ? incidents.source : feeder.data?.source;

  const assigned = url.searchParams.getAll("feeder");
  if (assigned.length > 1 || assigned[0] === "")
    return withheld(
      t.handoff.invalidFeeder,
      <>
        <Failure what={t.handoff.openOne} />
        <GoBack />
      </>,
    );
  if (assigned.length && assigned[0] !== source?.feeder) {
    if (source)
      return withheld(
        t.handoff.otherFeeder,
        <>
          <Failure what={t.handoff.selected(assigned[0], source.feeder)} />
          <GoBack />
        </>,
      );
    const read = register ? incidents.list : feeder;
    return withheld(
      t.handoff.checkingFeeder,
      read.problem ? (
        <>
          <Failure what={t.states.feederFailed} problem={read.problem} onRetry={read.retry} />
          <GoBack />
        </>
      ) : (
        <Loading>{t.handoff.checking}</Loading>
      ),
      feederAreas(remembered(assigned[0]), area),
    );
  }

  const pin = snapshotPin(url.searchParams);
  const changed = pin && pin !== "invalid" && source && !sameSnapshot(pin, source);
  if (pin === "invalid" || changed || incidents.mixed)
    return withheld(
      pin === "invalid" ? t.handoff.incomplete : t.handoff.changed,
      <>
        <Failure
          what={
            pin === "invalid"
              ? t.handoff.copyAgain
              : incidents.mixed
                ? t.handoff.mixed
                : pin && source && pin.head === source.head
                  ? t.handoff.otherInput
                  : t.handoff.otherReplay
          }
        />
        {pin && pin !== "invalid" && (
          <Facts
            rows={[
              [t.handoff.requestedHead, pin.head],
              source && source.head !== pin.head && [t.handoff.loadedHead, source.head],
              !!pin.input_sha256 && [t.handoff.requestedInput, pin.input_sha256],
              !!source?.input_sha256 &&
                pin.input_sha256 !== source.input_sha256 && [t.handoff.loadedInput, source.input_sha256],
            ]}
          />
        )}
        <div className="flex flex-wrap items-center gap-4">
          {pin !== "invalid" && (
            <Button strong icon="renew" onClick={() => window.location.reload()}>
              {t.handoff.recheck}
            </Button>
          )}
          <a href="/incidents">{t.handoff.openRegister}</a>
        </div>
      </>,
    );

  remember(source);
  const network = area === "network";
  return (
    <Shell
      area={area}
      areas={feederAreas(source ?? remembered(), area)}
      title={network ? (source?.feeder ?? t.areas.network) : t.areas[area]}
      place={network ? source && t.areas.network : source?.feeder}
      scope={source?.feeder}
      tab={incidents.id && t.incidents.evidenceTitle}
      band={source && <Band source={source} />}
      footer={source && <SourceFooter source={source} />}
      onBack={incidents.back}
    >
      {register ? (
        <Incidents {...incidents} />
      ) : (
        <div className="grid gap-4 px-4 py-4 md:px-(--page-gutter)">
          {feeder.problem ? (
            <Failure what={t.states.feederFailed} problem={feeder.problem} onRetry={feeder.retry} />
          ) : !feeder.data ? (
            <Loading rows={8} />
          ) : area === "config" ? (
            <Configuration view={feeder.data} />
          ) : area === "master" ? (
            <MasterData view={feeder.data} params={url.searchParams} />
          ) : (
            <Overview view={feeder.data} url={url} />
          )}
        </div>
      )}
    </Shell>
  );
}

const GoBack = () =>
  window.history.length > 1 ? (
    <div>
      <Button icon="back" onClick={() => window.history.back()}>
        {t.handoff.goBack}
      </Button>
    </div>
  ) : null;
