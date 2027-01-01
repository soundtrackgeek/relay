// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { api } from "../api/tauri";
import type { SearchHitsEvent, SearchRequest, ServerSearchResult } from "../types/relay";
import { SERVER_SEARCH_DELAY_MS, useServerSearch } from "./useServerSearch";

vi.mock("../api/tauri", () => ({
  api: { searchServer: vi.fn(), cancelServerSearch: vi.fn(), onSearchHits: vi.fn() },
}));

let emit: (event: SearchHitsEvent) => void;
let finish: (results: ServerSearchResult[]) => void;
const onHits = vi.fn();
const onDone = vi.fn();
const request = (query: string): SearchRequest => ({ query });

const start = (query: string) =>
  renderHook(({ req }) => useServerSearch(req, onHits, onDone), {
    initialProps: { req: request(query) as SearchRequest | null },
  });
const pause = () => act(() => vi.advanceTimersByTimeAsync(SERVER_SEARCH_DELAY_MS));

beforeEach(() => {
  vi.useFakeTimers();
  vi.mocked(api.onSearchHits).mockImplementation(async (handler) => {
    emit = handler;
    return () => {};
  });
  vi.mocked(api.searchServer).mockImplementation(
    () => new Promise((resolve) => (finish = resolve)),
  );
  vi.mocked(api.cancelServerSearch).mockResolvedValue();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.clearAllMocks();
});

test("waits for a pause in typing and skips very short queries", async () => {
  const hook = start("re");
  await pause();
  hook.rerender({ req: request("ret") });
  await act(() => vi.advanceTimersByTimeAsync(SERVER_SEARCH_DELAY_MS - 1));
  hook.rerender({ req: request("retro") });
  await pause();
  expect(vi.mocked(api.searchServer).mock.calls.map((c) => c[1].query)).toEqual(["retro"]);
});

test("collects hits as they arrive and reports the outcome", async () => {
  const { result } = start("retro");
  await pause();
  const id = vi.mocked(api.searchServer).mock.calls[0][0];

  act(() => emit({ request_id: id, message_ids: ["a"] }));
  act(() => emit({ request_id: "other", message_ids: ["x"] }));
  expect(result.current.getHitIds(request("retro"))).toEqual(["a"]);
  expect(result.current.getHitIds(request("else"))).toEqual([]);
  expect(onHits).toHaveBeenCalledTimes(1);

  await act(async () =>
    finish([
      {
        account_email: "me",
        message_ids: ["a", "b"],
        folders_searched: 1,
        truncated: true,
        errors: ["Spam: no"],
      },
    ]),
  );
  expect(result.current.getHitIds(request("retro"))).toEqual(["a", "b"]);
  expect(result.current.status).toEqual({
    state: "done",
    truncated: true,
    errors: ["me: Spam: no"],
  });
  expect(onDone).toHaveBeenCalledTimes(1);
});

test("cancels and ignores a search that was replaced", async () => {
  const hook = start("retro");
  await pause();
  const id = vi.mocked(api.searchServer).mock.calls[0][0];
  hook.rerender({ req: null });
  expect(api.cancelServerSearch).toHaveBeenCalledWith(id);
  act(() => emit({ request_id: id, message_ids: ["a"] }));
  await act(async () => finish([]));
  expect(onHits).not.toHaveBeenCalled();
  expect(hook.result.current.status.state).toBe("idle");
});
