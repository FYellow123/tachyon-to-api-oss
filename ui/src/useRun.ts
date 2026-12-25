import { useCallback, useState } from "react";
import type { Problem, Status } from "./api";
import { asProblem } from "./i18n";

/// What a page's switches and buttons share: which of them are running now (several at a time: a
/// connect waits for the user's login for minutes), and why the last one failed.
export function useRun(onStatus: (status: Status) => void) {
  const [error, setError] = useState<Problem | null>(null);
  const [busy, setBusy] = useState<ReadonlySet<string>>(new Set());

  const run = useCallback(
    async (what: string, action: () => Promise<Status | void>) => {
      setError(null);
      setBusy((running) => new Set(running).add(what));
      try {
        const next = await action();
        if (next) onStatus(next);
      } catch (e) {
        setError(asProblem(e));
      } finally {
        setBusy((running) => {
          const rest = new Set(running);
          rest.delete(what);
          return rest;
        });
      }
    },
    [onStatus],
  );

  return { busy, error, setError, run };
}
