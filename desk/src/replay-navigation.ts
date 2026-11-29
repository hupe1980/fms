import { useEffect } from "react";

export function useDeskTitle(view: string | null, scope?: string) {
  useEffect(() => {
    if (view) document.title = [view, scope, "FMS"].filter(Boolean).join(" · ");
  }, [view, scope]);
}

function keepsFeederContext(path: string) {
  return (
    ["/", "/master-data", "/configuration", "/incidents", "/control-profile"].includes(path) ||
    path.startsWith("/incidents/")
  );
}

// A workstation can host a different recording after restart. Keep an existing
// station assignment and evidence pin throughout same-replay navigation.
export function replayHref(href: string, from = new URL(window.location.href)) {
  if (!href.startsWith("/") || !keepsFeederContext(from.pathname)) return href;
  const target = new URL(href, from);
  if (target.origin !== from.origin || !keepsFeederContext(target.pathname)) return href;
  const keys = ["feeder"];
  if (!target.searchParams.has("head") && !target.searchParams.has("input")) keys.push("head", "input");
  for (const key of keys) {
    if (!target.searchParams.has(key)) {
      for (const value of from.searchParams.getAll(key)) target.searchParams.append(key, value);
    }
  }
  return target.pathname + target.search + target.hash;
}
