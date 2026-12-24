// The address is the state: filters, selection and tab live in it, so Back works, a reload loses
// nothing and every view can be sent as a link. Nothing in it is trusted: the service's own
// identity decides whether a pinned or assigned link is shown (Workspace.tsx).
import { type ComponentPropsWithRef, useEffect, useSyncExternalStore } from "react";
import { flushSync } from "react-dom";
import { t } from "./words";

function subscribe(notify: () => void) {
  window.addEventListener("popstate", notify);
  return () => window.removeEventListener("popstate", notify);
}
export function useLocation() {
  return new URL(useSyncExternalStore(subscribe, () => window.location.href));
}
const announce = () => window.dispatchEvent(new PopStateEvent("popstate"));

const feederPages = ["/", "/master-data", "/configuration", "/incidents", "/control-profile"];
const keepsFeeder = (path: string) => feederPages.includes(path) || path.startsWith("/incidents/");

/**
 * The address a link leads to. A chosen language always comes along. A workstation can host a
 * different recording after a restart, so within one feeder's pages the station assignment and
 * the evidence pin come along too.
 */
export function deskHref(href: string, from = new URL(window.location.href)) {
  if (!href.startsWith("/")) return href;
  const target = new URL(href, from);
  if (target.origin !== from.origin) return href;
  const keys = ["lang"];
  if (keepsFeeder(from.pathname) && keepsFeeder(target.pathname)) {
    keys.push("feeder");
    if (!target.searchParams.has("head") && !target.searchParams.has("input")) keys.push("head", "input");
  }
  for (const key of keys) {
    if (!target.searchParams.has(key)) {
      for (const value of from.searchParams.getAll(key)) target.searchParams.append(key, value);
    }
  }
  return target.pathname + target.search + target.hash;
}

/** `arrived` runs once the new view stands, so it can take the focus. */
export function navigate(path: string, state: unknown = null, arrived?: () => void) {
  const href = deskHref(path);
  const go = () => {
    flushSync(() => {
      window.history.pushState(state, "", href);
      announce();
    });
    arrived?.();
  };
  const moves = new URL(href, window.location.href).pathname !== window.location.pathname;
  if (moves && document.startViewTransition) document.startViewTransition(go);
  else go();
}

/** Moves the focus to the content, past the frame. */
export const toContent = () => document.getElementById("workspace")?.focus();

/** Change parts of the current address: a new step for `push`, otherwise in place. */
export function setParams(changes: Record<string, string | undefined>, push = false) {
  const url = new URL(window.location.href);
  for (const [key, value] of Object.entries(changes)) {
    if (value) url.searchParams.set(key, value);
    else url.searchParams.delete(key);
  }
  if (push) window.history.pushState(null, "", url);
  else window.history.replaceState(window.history.state, "", url);
  announce();
}

export const plainClick = (e: React.MouseEvent) =>
  !e.button && !e.metaKey && !e.altKey && !e.ctrlKey && !e.shiftKey;

/** `leave` is remembered on the page being left, so Back can restore the focused row. */
export function Link({
  href,
  children,
  state,
  leave,
  ...props
}: ComponentPropsWithRef<"a"> & { href: string; state?: unknown; leave?: object }) {
  return (
    <a
      href={deskHref(href)}
      {...props}
      onClick={(e) => {
        if (!plainClick(e)) return;
        e.preventDefault();
        if (leave) window.history.replaceState({ ...window.history.state, ...leave }, "");
        navigate(href, state);
      }}
    >
      {children}
    </a>
  );
}

/** A positive whole number from the address or a control; anything else is `fallback`. */
export function whole(raw: string | null, fallback = 0) {
  const value = Number(raw);
  return Number.isSafeInteger(value) && value > 0 ? value : fallback;
}

export function path(base: string, fields: Record<string, string | undefined>) {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(fields)) if (value) params.set(key, value);
  return base + (params.size ? `?${params}` : "");
}

export function useDeskTitle(view: string | null, scope?: string) {
  useEffect(() => {
    if (view) document.title = [view, scope, t.brand.name].filter(Boolean).join(" · ");
  }, [view, scope]);
}

export type Snapshot = { head: string; input_sha256?: string | null };
const pinOf = (snapshot?: Snapshot) =>
  snapshot ? { head: snapshot.head, input: snapshot.input_sha256 ?? "log" } : {};

export const nodeUrl = (node: string, snapshot?: Snapshot) => path("/", { node, ...pinOf(snapshot) });

export function address(id: string | undefined, q: string, offset = 0, evidence = 0, snapshot?: Snapshot) {
  return path(id ? `/incidents/${encodeURIComponent(id)}` : "/incidents", {
    ...pinOf(snapshot),
    q,
    offset: offset ? String(offset) : "",
    evidence: evidence ? String(evidence) : "",
  });
}

type Pin = Snapshot | "invalid" | null;
const sha256 = /^[0-9a-f]{64}$/;

export function snapshotPin(params: URLSearchParams): Pin {
  const heads = params.getAll("head");
  const inputs = params.getAll("input");
  if (!heads.length && !inputs.length) return null;
  const [head] = heads;
  const [input] = inputs;
  if (
    heads.length !== 1 ||
    inputs.length !== 1 ||
    !sha256.test(head) ||
    (input !== "log" && !sha256.test(input))
  )
    return "invalid";
  return { head, input_sha256: input === "log" ? null : input };
}

export const sameSnapshot = (a: Snapshot, b: Snapshot) =>
  a.head === b.head && (a.input_sha256 ?? null) === (b.input_sha256 ?? null);
export const sameFeederSnapshot = (a: Snapshot & { feeder: string }, b: Snapshot & { feeder: string }) =>
  a.feeder === b.feeder && sameSnapshot(a, b);
