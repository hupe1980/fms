import { useEffect, useState, useSyncExternalStore } from "react";
import type { components } from "./schema";

export type Schema = components["schemas"];
/** What went wrong: the HTTP status the service answered with, or none if it never answered. */
export type Problem = { status?: number };

type Result<T> = {
  path: string | null;
  data?: T;
  problem?: Problem;
  location?: string | null;
  demos?: string | null;
  attemptCount?: number;
};

export function useRead<T>(path: string | null, refreshAt?: string) {
  const [result, setResult] = useState<Result<T>>({ path: null });
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    if (!path) return;
    const controller = new AbortController();
    const settle = (next: Omit<Result<T>, "path">) => {
      if (!controller.signal.aborted) setResult({ path, ...next });
    };
    fetch(path, {
      signal: controller.signal,
      credentials: "same-origin",
      cache: refreshAt ? "no-store" : attempt ? "reload" : "default",
    })
      .then(async (response) => {
        if (!response.ok) return settle({ problem: { status: response.status } });
        settle({
          data: (await response.json()) as T,
          location: response.headers.get("Content-Location"),
          demos: response.headers.get("FMS-Demo-Cases"),
          attemptCount: Number(response.headers.get("FMS-Attempt-Count")),
        });
      })
      .catch(() => settle({ problem: {} }));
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
export type Read<T> = ReturnType<typeof useRead<T>>;

/** Below this width list and detail take turns instead of standing side by side. */
const onePane = window.matchMedia("(width < 64rem)");
function subscribePanes(update: () => void) {
  onePane.addEventListener("change", update);
  return () => onePane.removeEventListener("change", update);
}
export const useTwoPanes = () => useSyncExternalStore(subscribePanes, () => !onePane.matches);
