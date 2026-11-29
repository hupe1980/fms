import { type ComponentPropsWithRef, useSyncExternalStore } from "react";

import { replayHref } from "./replay-navigation";

function subscribe(notify: () => void) {
  window.addEventListener("popstate", notify);
  return () => window.removeEventListener("popstate", notify);
}

export function useLocation() {
  return new URL(useSyncExternalStore(subscribe, () => window.location.href));
}

export function navigate(path: string, state: unknown = null) {
  window.history.pushState(state, "", replayHref(path));
  window.dispatchEvent(new PopStateEvent("popstate"));
}

export function Link({
  href,
  children,
  state,
  ...props
}: ComponentPropsWithRef<"a"> & { href: string; state?: unknown }) {
  return (
    <a
      href={replayHref(href)}
      {...props}
      onClick={(e) => {
        if (e.button || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
        e.preventDefault();
        navigate(href, state);
      }}
    >
      {children}
    </a>
  );
}

type Snapshot = { head: string; input_sha256?: string | null };

export function nodeUrl(node: string, snapshot?: Snapshot) {
  const params = new URLSearchParams({ node });
  if (snapshot) {
    params.set("head", snapshot.head);
    params.set("input", snapshot.input_sha256 ?? "log");
  }
  return `/?${params}`;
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

export function sameSnapshot(a: Snapshot, b: Snapshot) {
  return a.head === b.head && (a.input_sha256 ?? null) === (b.input_sha256 ?? null);
}

export function sameFeederSnapshot(a: Snapshot & { feeder: string }, b: Snapshot & { feeder: string }) {
  return a.feeder === b.feeder && sameSnapshot(a, b);
}

export function address(id: string | undefined, q: string, offset = 0, evidence = 0, snapshot?: Snapshot) {
  const params = new URLSearchParams();
  if (snapshot) {
    params.set("head", snapshot.head);
    params.set("input", snapshot.input_sha256 ?? "log");
  }
  if (q) params.set("q", q);
  if (offset) params.set("offset", String(offset));
  if (evidence) params.set("evidence", String(evidence));
  return (id ? `/incidents/${encodeURIComponent(id)}` : "/incidents") + (params.size ? `?${params}` : "");
}
