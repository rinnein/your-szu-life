/** @vitest-environment jsdom */

import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import { invoke } from "@tauri-apps/api/core";
import type { HlsConfig, LoaderConfiguration, LoaderContext } from "hls.js";
import { MediaLoader, toMediaUrl } from "./mediaLoader";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
  Channel: class {
    onmessage: ((message: string) => void) | null = null;
  },
}));

const config = { loadPolicy: { maxLoadTimeMs: 1000 } } as LoaderConfiguration;

function start() {
  const loader = new MediaLoader({} as HlsConfig);
  const callbacks = { onSuccess: vi.fn(), onError: vi.fn(), onTimeout: vi.fn() };
  const url = toMediaUrl("https://jxxk.szu.edu.cn/a.ts");
  loader.load({ url, responseType: "arraybuffer" } as LoaderContext, config, callbacks);
  return { loader, callbacks };
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => {
  vi.useRealTimers();
  vi.clearAllMocks();
});

describe("MediaLoader", () => {
  it.each([
    [{ kind: "upstream", status: 503, message: "m" }, 503],
    [{ kind: "expired", status: 403, message: "m" }, 403],
    [{ kind: "network", status: 0, message: "m" }, 502],
  ])("把后端错误 %o 映射为状态码 %i", async (error, code) => {
    vi.mocked(invoke).mockRejectedValue(error);
    const { callbacks } = start();
    await vi.advanceTimersByTimeAsync(0);
    expect(callbacks.onError.mock.calls[0][0]).toEqual({ code, text: "m" });
  });

  it("后端超时与本地超时都走 onTimeout", async () => {
    vi.mocked(invoke).mockRejectedValue({ kind: "timeout", status: 0, message: "m" });
    const rejected = start();
    await vi.advanceTimersByTimeAsync(0);
    expect(rejected.callbacks.onTimeout).toHaveBeenCalledTimes(1);

    vi.mocked(invoke).mockReturnValue(new Promise(() => {}));
    const hung = start();
    await vi.advanceTimersByTimeAsync(1000);
    expect(hung.callbacks.onTimeout).toHaveBeenCalledTimes(1);
    expect(hung.callbacks.onError).not.toHaveBeenCalled();
  });

  it("中止后丢弃结果且不再超时", async () => {
    vi.mocked(invoke).mockRejectedValue({ kind: "network", status: 0, message: "m" });
    const { loader, callbacks } = start();
    loader.abort();
    await vi.advanceTimersByTimeAsync(2000);
    expect(callbacks.onError).not.toHaveBeenCalled();
    expect(callbacks.onTimeout).not.toHaveBeenCalled();
  });
});
