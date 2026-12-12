import { useEffect, useState } from "react";
import type { components } from "./schema";
export type Schema = components["schemas"];

export function useRead<T>(path: string | null, refreshAt?: string) {
  const [result, setResult] = useState<{
    path: string | null;
    data?: T;
    error?: string;
    status?: number;
    location?: string | null;
    demos?: string | null;
    attemptCount?: number;
  }>({
    path: null,
  });
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    if (!path) return;
    const controller = new AbortController();
    fetch(path, {
      signal: controller.signal,
      credentials: "same-origin",
      cache: refreshAt ? "no-store" : attempt ? "reload" : "default",
    })
      .then(async (response) => {
        if (!response.ok) {
          if (!controller.signal.aborted)
            setResult({
              path,
              status: response.status,
              error:
                response.status === 401
                  ? "Sign in to open this feeder."
                  : `Request failed (HTTP ${response.status}).`,
            });
          return;
        }
        const data: T = await response.json();
        if (!controller.signal.aborted)
          setResult({
            path,
            data,
            location: response.headers.get("Content-Location"),
            demos: response.headers.get("FMS-Demo-Cases"),
            attemptCount: Number(response.headers.get("FMS-Attempt-Count")),
          });
      })
      .catch((error) => {
        if (!controller.signal.aborted) setResult({ path, error: String(error.message) });
      });
    return () => controller.abort();
  }, [path, attempt, refreshAt]);
  return {
    ...(result.path === path ? result : {}),
    retry: () => {
      setResult({ path: null });
      setAttempt((n) => n + 1);
    },
  };
}

const full = new Intl.DateTimeFormat("en-GB", {
  timeZone: "Europe/Berlin",
  day: "2-digit",
  month: "short",
  year: "numeric",
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
  timeZoneName: "shortOffset",
});
export function time(at: string) {
  return full.format(new Date(at));
}
export function age(at: string) {
  const hours = (Date.now() - Date.parse(at)) / 3600000;
  if (hours < 0) return "Ahead of host clock";
  if (hours < 1) return "Less than an hour ago";
  return hours < 48 ? `${Math.floor(hours)} h ago` : `${Math.floor(hours / 24)} days ago`;
}
export function Outcome({ outcome }: { outcome: string }) {
  const tone = [
    "Confirmed",
    "Peer reported release",
    "Limit confirmed by MSB",
    "Release confirmed by MSB",
  ].includes(outcome)
    ? "confirmed"
    : [
          "Unconfirmed",
          "Failsafe",
          "Unknown",
          "Stale",
          "Shortfall",
          "Refused",
          "Release refused",
          "Limit unresolved",
          "Limit withheld",
          "Release unresolved",
          "Not determinable",
          "Limit refused by MSB",
          "Release refused by MSB",
          "Release withheld",
        ].includes(outcome)
      ? "attention"
      : "";
  return <span className={`outcome ${tone}`}>{outcome}</span>;
}
