/** @vitest-environment jsdom */
import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { usePaperSubmissionWatcher } from "./use-paper-submission-watcher";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));

type Payload = { cid: string; taskId: string };
let handlers: Array<(event: { payload: Payload }) => void>;
let unlisten: ReturnType<typeof vi.fn<() => void>>;

beforeEach(() => {
  vi.clearAllMocks();
  vi.useFakeTimers();
  handlers = [];
  unlisten = vi.fn<() => void>();
  vi.mocked(listen).mockImplementation((...args: Parameters<typeof listen>) => {
    handlers.push(args[1] as (event: { payload: Payload }) => void);
    return Promise.resolve(unlisten);
  });
  vi.mocked(invoke).mockResolvedValue(false);
});

afterEach(() => {
  vi.useRealTimers();
});

describe("usePaperSubmissionWatcher", () => {
  it("ignores unrelated events and fires once for a matching submission", async () => {
    const onSubmitted = vi.fn();
    const { unmount } = renderHook(() =>
      usePaperSubmissionWatcher({
        cid: "42",
        taskId: "99",
        enabled: true,
        onSubmitted,
      }),
    );
    await act(async () => {
      await Promise.resolve();
    });

    act(() => {
      handlers[0]?.({ payload: { cid: "other", taskId: "99" } });
      handlers[0]?.({ payload: { cid: "42", taskId: "other" } });
    });
    expect(onSubmitted).not.toHaveBeenCalled();

    act(() => {
      handlers[0]?.({ payload: { cid: "42", taskId: "99" } });
      handlers[0]?.({ payload: { cid: "42", taskId: "99" } });
    });
    expect(onSubmitted).toHaveBeenCalledTimes(1);
    expect(unlisten).toHaveBeenCalledTimes(1);

    unmount();
    expect(unlisten).toHaveBeenCalledTimes(1);
  });

  it("polls every 4s and stops after a submitted result", async () => {
    vi.mocked(invoke).mockResolvedValueOnce(false).mockResolvedValueOnce(true);
    const onSubmitted = vi.fn();
    renderHook(() =>
      usePaperSubmissionWatcher({
        cid: "42",
        taskId: "99",
        enabled: true,
        onSubmitted,
      }),
    );
    await act(async () => {
      await Promise.resolve();
    });

    await act(async () => {
      await vi.advanceTimersByTimeAsync(4000);
    });
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenLastCalledWith("uooc_paper_submitted", {
      cid: "42",
      taskId: "99",
    });
    expect(onSubmitted).not.toHaveBeenCalled();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(4000);
    });
    expect(invoke).toHaveBeenCalledTimes(2);
    expect(onSubmitted).toHaveBeenCalledTimes(1);
    expect(unlisten).toHaveBeenCalledTimes(1);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(12000);
    });
    expect(invoke).toHaveBeenCalledTimes(2);
    expect(onSubmitted).toHaveBeenCalledTimes(1);
  });

  it("accepts a submitted result resolving on the final tick", async () => {
    let call = 0;
    vi.mocked(invoke).mockImplementation(async () => {
      call += 1;
      return call === 45;
    });
    const onSubmitted = vi.fn();
    renderHook(() =>
      usePaperSubmissionWatcher({
        cid: "42",
        taskId: "99",
        enabled: true,
        onSubmitted,
      }),
    );
    await act(async () => {
      await Promise.resolve();
    });

    await act(async () => {
      await vi.advanceTimersByTimeAsync(45 * 4000);
    });
    expect(invoke).toHaveBeenCalledTimes(45);
    expect(onSubmitted).toHaveBeenCalledTimes(1);
    expect(unlisten).toHaveBeenCalledTimes(1);
  });

  it("caps polling at 45 ticks (3 minutes) without a false positive", async () => {
    const onSubmitted = vi.fn();
    renderHook(() =>
      usePaperSubmissionWatcher({
        cid: "42",
        taskId: "99",
        enabled: true,
        onSubmitted,
      }),
    );
    await act(async () => {
      await Promise.resolve();
    });

    await act(async () => {
      await vi.advanceTimersByTimeAsync(45 * 4000);
    });
    expect(invoke).toHaveBeenCalledTimes(45);
    expect(onSubmitted).not.toHaveBeenCalled();
    expect(unlisten).toHaveBeenCalledTimes(1);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(4000);
    });
    expect(invoke).toHaveBeenCalledTimes(45);
  });

  it("does nothing while disabled and cleans up on unmount", async () => {
    const onSubmitted = vi.fn();
    const { rerender, unmount } = renderHook(
      ({ enabled }: { enabled: boolean }) =>
        usePaperSubmissionWatcher({
          cid: "42",
          taskId: "99",
          enabled,
          onSubmitted,
        }),
      { initialProps: { enabled: false } },
    );
    await act(async () => {
      await Promise.resolve();
    });
    expect(listen).not.toHaveBeenCalled();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(8000);
    });
    expect(invoke).not.toHaveBeenCalled();

    rerender({ enabled: true });
    await act(async () => {
      await Promise.resolve();
    });
    expect(listen).toHaveBeenCalledTimes(1);
    unmount();
    expect(unlisten).toHaveBeenCalledTimes(1);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(8000);
    });
    expect(invoke).not.toHaveBeenCalled();
  });

  it("uses the latest callback without restarting the watcher", async () => {
    const first = vi.fn();
    const second = vi.fn();
    const { rerender } = renderHook(
      ({ onSubmitted }: { onSubmitted: () => void }) =>
        usePaperSubmissionWatcher({
          cid: "42",
          taskId: "99",
          enabled: true,
          onSubmitted,
        }),
      { initialProps: { onSubmitted: first } },
    );
    await act(async () => {
      await Promise.resolve();
    });
    rerender({ onSubmitted: second });
    expect(listen).toHaveBeenCalledTimes(1);

    act(() => {
      handlers[0]?.({ payload: { cid: "42", taskId: "99" } });
    });
    expect(first).not.toHaveBeenCalled();
    expect(second).toHaveBeenCalledTimes(1);
  });
});
