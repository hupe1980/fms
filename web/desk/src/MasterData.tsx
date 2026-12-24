import { useEffect, useRef, useState } from "react";
import { day, kw, number, percent, seconds } from "./format";
import { address, Link, navigate, nodeUrl, path, sameFeederSnapshot, whole } from "./navigation";
import { MissingModel } from "./Overview";
import { type Schema, useRead } from "./read";
import {
  Button,
  Disclosure,
  Empty,
  Facts,
  Failure,
  Head,
  Loading,
  Onward,
  Pages,
  Panel,
  Said,
  SearchField,
  walk,
} from "./ui";
import { kindTerm, t } from "./words";

type View = Schema["FeederView"];
const PAGE = 25;

function Premises({
  site,
  source,
  selected,
}: {
  site: Schema["Premises"];
  source: View["source"];
  selected: boolean;
}) {
  const card = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (selected) card.current?.querySelector("summary")?.focus();
  }, [selected]);
  return (
    <div ref={card} className="border-b border-separator py-2">
      <Disclosure
        className="site-card"
        open={selected || undefined}
        summary={
          <>
            {site.id}{" "}
            <span className="ml-2 font-normal text-text-2">
              {t.master.summary(site.node, number(site.devices.length))}
            </span>
          </>
        }
      >
        <div className="site-inside grid gap-4 py-2">
          <Facts rows={[[t.master.fuse, kw(site.fuse_kw)]]} />
          <div className="grid gap-4 sm:grid-cols-2">
            <section>
              <h3 className="mb-1 text-headline">{t.master.devices}</h3>
              {site.devices.length ? (
                <ul className="grid gap-1">
                  {site.devices.map((d) => (
                    <li key={d.id}>
                      <strong className="font-semibold">{d.id}</strong> ·{" "}
                      {t.master.kinds[d.kind] ?? <Said>{d.kind}</Said>} · {kw(d.nominal_kw)} ·{" "}
                      {t.master.commissioned(day(d.commissioned))}
                    </li>
                  ))}
                </ul>
              ) : (
                <p className="text-text-2">{t.master.noDevices}</p>
              )}
            </section>
            <section>
              <h3 className="mb-1 text-headline">{t.master.targets}</h3>
              {site.targets.length ? (
                <ul className="grid gap-1">
                  {site.targets.map((target) => (
                    <li key={target.id}>
                      <strong className="font-semibold">{target.id}</strong> · {t.evidence.mode[target.mode]}
                      {target.resource && ` · ${target.resource}`}
                      <span className="block text-callout text-text-2">
                        {t.master.members(target.members.join(", "))}
                      </span>
                    </li>
                  ))}
                </ul>
              ) : (
                <p className="text-text-2">{t.master.noTargets}</p>
              )}
            </section>
          </div>
          <div className="flex flex-wrap gap-x-6 gap-y-1">
            <Onward href={nodeUrl(site.node, source)}>{t.evidence.locate(site.node)}</Onward>
            <Onward href={address(undefined, site.id, 0, 0, source)}>{t.evidence.findFor(site.id)}</Onward>
          </div>
        </div>
      </Disclosure>
    </div>
  );
}

export function MasterData({ view, params }: { view: View; params: URLSearchParams }) {
  const { model, source } = view;
  const query = params.get("q") ?? "";
  const premises = params.get("premises") ?? "";
  const node = params.get("node") ?? "";
  const offset = whole(params.get("offset"));
  const [input, setInput] = useState(query);
  // Another address brings its own term; the field itself stays, and with it the focus.
  const [shown, setShown] = useState(query);
  if (shown !== query) {
    setShown(query);
    setInput(query);
  }
  const fields = { q: query, node, premises };
  const result = useRead<Schema["PremisesPage"]>(
    model
      ? path("/api/v1/premises", { ...fields, q: kindTerm(query, t.master.kinds), offset: String(offset) })
      : null,
  );
  if (!model) return <MissingModel />;
  const page = result.data?.page;
  return (
    <Panel aria-labelledby="inventory-title">
      <Head
        id="inventory-title"
        title={t.master.title}
        note={t.master.size(number(model.premises_count), number(model.device_count))}
      >
        <search className="w-full sm:w-96">
          <form
            className="flex items-end gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              navigate(path("/master-data", { node, q: input.trim() }));
            }}
          >
            <SearchField
              id="inventory-query"
              className="min-w-0 flex-1"
              label={t.master.search}
              placeholder={t.master.hint}
              value={input}
              onChange={(e) => setInput(e.target.value)}
            />
            <Button type="submit">{t.states.search}</Button>
          </form>
        </search>
      </Head>
      {node && (
        <p className="mb-2">
          {t.master.node(node)} · <Link href={path("/master-data", { q: query })}>{t.master.allNodes}</Link>
        </p>
      )}
      {premises && (
        <p className="mb-2">
          {t.master.one(premises)} · <Link href="/master-data">{t.master.all}</Link>
        </p>
      )}
      {result.problem ? (
        <Failure what={t.states.premisesFailed} problem={result.problem} onRetry={result.retry} />
      ) : result.data && !sameFeederSnapshot(result.data.source, source) ? (
        <Failure what={t.master.mismatch}>
          <a href="/master-data">{t.coverage.reload}</a>
        </Failure>
      ) : page ? (
        <>
          <p role="status" className="text-callout text-text-2">
            {page.items.length
              ? t.master.range(number(offset + 1), number(offset + page.items.length), number(page.total))
              : ""}
          </p>
          {!page.items.length && <Empty title={t.master.none} />}
          {/* biome-ignore lint/a11y/noStaticElementInteractions: Arrow keys walk the disclosures inside. */}
          <div onKeyDown={walk}>
            {page.items.map((site) => (
              <Premises key={site.id} site={site} source={source} selected={site.id === premises} />
            ))}
          </div>
          <Pages
            label={t.master.pages}
            previous={
              offset > 0
                ? path("/master-data", { ...fields, offset: String(Math.max(0, offset - PAGE)) })
                : undefined
            }
            next={
              page.next_offset !== null
                ? path("/master-data", { ...fields, offset: String(page.next_offset) })
                : undefined
            }
          />
        </>
      ) : (
        <Loading rows={8} />
      )}
    </Panel>
  );
}

export function Configuration({ view }: { view: View }) {
  const c = view.model?.configuration;
  return (
    <>
      {c ? (
        <div className="grid gap-4 lg:grid-cols-2">
          <Panel>
            <Head title={t.config.model} />
            <Facts
              rows={[
                [t.config.topology, c.topology_revision],
                [t.config.assignments, c.assignments_revision],
                [t.config.ruleSet, c.rule_set],
              ]}
            />
          </Panel>
          <Panel>
            <Head title={t.config.settings} />
            <Facts
              rows={[
                [t.config.trigger, percent(c.trigger, 3)],
                [t.config.switching, t.config.ofTargets(percent(c.max_switch_share, 3))],
                [t.config.maxAge, seconds(c.max_data_age_seconds)],
                [t.config.duration, seconds(c.command_seconds)],
                [t.config.ack, seconds(c.ack_seconds)],
                [t.config.attempts, number(c.max_attempts)],
              ]}
            />
          </Panel>
        </div>
      ) : (
        <MissingModel />
      )}
      <Panel>
        <Head title={t.config.change} />
        <div className="measure grid gap-3">
          <p>{t.config.changeHelp}</p>
          <pre className="rounded-control bg-fill p-3 text-callout whitespace-pre-wrap wrap-anywhere">
            {"fmsd commission feeder.json --on YYYY-MM-DD\nfmsd serve --bundle feeder.json"}
          </pre>
          <p>{t.config.changeDate}</p>
        </div>
      </Panel>
    </>
  );
}
