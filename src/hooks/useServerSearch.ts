import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api/tauri";
import type { SearchRequest, ServerSearchResult } from "../types/relay";

/** Waits for a pause in typing, since each search downloads its matches. */
export const SERVER_SEARCH_DELAY_MS = 800;
const MIN_QUERY_LENGTH = 3;

export interface ServerSearchStatus {
  state: "idle" | "searching" | "done";
  truncated: boolean;
  errors: string[];
}

const IDLE: ServerSearchStatus = { state: "idle", truncated: false, errors: [] };

/**
 * Runs `request` on the mail servers after the local results are shown. Matches are downloaded into
 * the local cache; `onHits` fires whenever `getHitIds` has new ids to list.
 */
export function useServerSearch(
  request: SearchRequest | null,
  onHits: () => void,
  onDone: () => void,
) {
  const key = useMemo(() => (request ? JSON.stringify(request) : ""), [request]);
  const hits = useRef<{ key: string; ids: Set<string> }>({ key: "", ids: new Set() });
  const callbacks = useRef({ onHits, onDone });
  const [status, setStatus] = useState(IDLE);

  useEffect(() => {
    callbacks.current = { onHits, onDone };
  });

  useEffect(() => {
    const parsed = key ? (JSON.parse(key) as SearchRequest) : null;
    hits.current = { key, ids: new Set() };
    setStatus(IDLE);
    if (!parsed || parsed.query.length < MIN_QUERY_LENGTH) return;
    setStatus({ ...IDLE, state: "searching" });

    const requestId = crypto.randomUUID();
    let active = true;
    let started = false;
    let unlisten: (() => void) | undefined;

    const addHits = (ids: string[]) => {
      const known = hits.current.ids;
      const before = known.size;
      ids.forEach((id) => known.add(id));
      if (known.size > before) callbacks.current.onHits();
    };
    const finish = (results: ServerSearchResult[]) => {
      if (!active) return;
      addHits(results.flatMap((r) => r.message_ids));
      setStatus({
        state: "done",
        truncated: results.some((r) => r.truncated),
        errors: results.flatMap((r) => r.errors.map((e) => `${r.account_email}: ${e}`)),
      });
      callbacks.current.onDone();
    };

    const timer = window.setTimeout(async () => {
      try {
        const stop = await api.onSearchHits((event) => {
          if (active && event.request_id === requestId) addHits(event.message_ids);
        });
        if (!active) {
          stop();
          return;
        }
        unlisten = stop;
        started = true;
        finish(await api.searchServer(requestId, parsed));
      } catch (e) {
        if (active) setStatus({ state: "done", truncated: false, errors: [String(e)] });
      }
    }, SERVER_SEARCH_DELAY_MS);

    return () => {
      active = false;
      window.clearTimeout(timer);
      unlisten?.();
      if (started) api.cancelServerSearch(requestId).catch(() => {});
    };
  }, [key]);

  /** Ids found so far for `forRequest`, or none if the search has moved on. */
  const getHitIds = useCallback(
    (forRequest: SearchRequest) =>
      hits.current.key === JSON.stringify(forRequest) ? [...hits.current.ids] : [],
    [],
  );

  return { status, getHitIds };
}
