// Today's requests, kept up to date from "request" events. Shared by the status page (today
// tile), the navigation (running count) and the request log (when it shows today).

import { useEffect, useMemo, useState } from "react";
import { api, onRequest, type RequestRecord } from "./api";
import { dayOf, today } from "./format";

/// Newest first.
export function byStart(a: RequestRecord, b: RequestRecord) {
  return a.started < b.started ? 1 : a.started > b.started ? -1 : 0; // the same notation: as text
}

export function upsert(records: RequestRecord[], record: RequestRecord): RequestRecord[] {
  const rest = records.filter((r) => r.id !== record.id);
  return [record, ...rest].sort(byStart);
}

export function useTodayRequests(): RequestRecord[] {
  const [records, setRecords] = useState<RequestRecord[]>([]);
  useEffect(() => {
    let alive = true;
    // Earlier days go as the new ones come: the app runs for days.
    const unlisten = onRequest((record) => {
      const day = today();
      setRecords((current) => upsert(current.filter((r) => dayOf(r.started) === day), record));
    });
    api
      .requestLog(today())
      .then((list) => {
        if (!alive) return;
        // Events that arrived while loading are newer than the loaded copies.
        setRecords((current) => current.reduce(upsert, [...list].sort(byStart)));
      })
      .catch(() => {}); // the list starts empty then, and fills with the requests that come
    return () => {
      alive = false;
      unlisten.then((stop) => stop());
    };
  }, []);
  // Past midnight, yesterday's records drop out (the next event re-renders).
  const day = today();
  return useMemo(() => records.filter((r) => dayOf(r.started) === day), [records, day]);
}
