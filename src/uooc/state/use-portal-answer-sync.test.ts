/** @vitest-environment jsdom */
import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import { listen } from "@tauri-apps/api/event";
import { usePortalAnswerSync } from "./use-portal-answer-sync";

vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

type Payload = { cid: string; taskId: string; answers: Record<string, string[]> };
let handlers: Array<(event: { payload: Payload }) => void>;
let unlisten: ReturnType<typeof vi.fn<() => void>>;

beforeEach(() => {
  vi.clearAllMocks();
  handlers = [];
  unlisten = vi.fn<() => void>();
  vi.mocked(listen).mockImplementation((...args: Parameters<typeof listen>) => {
    handlers.push(args[1] as (event: { payload: Payload }) => void);
    return Promise.resolve(unlisten);
  });
});

afterEach(() => {
  vi.clearAllMocks();
});

describe("usePortalAnswerSync", () => {
  it("forwards answers for the matching cid and task, ignoring others", async () => {
    const onAnswers = vi.fn();
    renderHook(() => usePortalAnswerSync({ cid: "42", taskId: "99", enabled: true, onAnswers }));
    await act(async () => {
      await Promise.resolve();
    });

    act(() => {
      handlers[0]?.({ payload: { cid: "other", taskId: "99", answers: { q1: ["a"] } } });
      handlers[0]?.({ payload: { cid: "42", taskId: "other", answers: { q1: ["a"] } } });
    });
    expect(onAnswers).not.toHaveBeenCalled();

    act(() => {
      handlers[0]?.({ payload: { cid: "42", taskId: "99", answers: { q1: ["b"] } } });
    });
    expect(onAnswers).toHaveBeenCalledWith({ q1: ["b"] });
  });

  it("does not subscribe while disabled and cleans up on unmount", async () => {
    const { unmount } = renderHook(() =>
      usePortalAnswerSync({ cid: "42", taskId: "99", enabled: false, onAnswers: vi.fn() }),
    );
    expect(listen).not.toHaveBeenCalled();
    unmount();

    const onAnswers = vi.fn();
    const { unmount: unmount2 } = renderHook(() =>
      usePortalAnswerSync({ cid: "42", taskId: "99", enabled: true, onAnswers }),
    );
    await act(async () => {
      await Promise.resolve();
    });
    expect(listen).toHaveBeenCalledTimes(1);
    unmount2();
    expect(unlisten).toHaveBeenCalledTimes(1);
  });
});
