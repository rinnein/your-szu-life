/** @vitest-environment jsdom */

import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import { OUTAGE_RETRY_MS, PlayerTile, REBUILD_DELAYS_MS } from "./PlayerTile";
import { toMediaUrl } from "./mediaLoader";

const mocks = vi.hoisted(() => {
  type Handler = (event: string, data?: unknown) => void;
  const hls: MockHls[] = [];
  const players: MockArtplayer[] = [];
  class MockHls {
    handlers: Record<string, Handler> = {};
    url = "";
    startLoad = vi.fn();
    stopLoad = vi.fn();
    recoverMediaError = vi.fn();
    destroy = vi.fn();
    constructor() {
      hls.push(this);
    }
    loadSource(url: string) {
      this.url = url;
    }
    attachMedia() {}
    on(event: string, handler: Handler) {
      this.handlers[event] = handler;
    }
    fail(details: string, code?: number, type = "networkError") {
      this.handlers.error("error", { fatal: true, type, details, response: { code } });
    }
  }
  Object.assign(MockHls, {
    isSupported: () => true,
    Events: { ERROR: "error", FRAG_BUFFERED: "fragBuffered" },
    ErrorTypes: { NETWORK_ERROR: "networkError", MEDIA_ERROR: "mediaError" },
  });
  class MockArtplayer {
    video = document.createElement("video");
    subtitle = { switch: vi.fn(async () => {}), show: false };
    play = vi.fn(async () => {});
    private destroyed: (() => void)[] = [];
    constructor(options: {
      container: HTMLElement;
      url: string;
      muted: boolean;
      customType: { m3u8: (video: HTMLVideoElement, url: string, art: unknown) => void };
    }) {
      options.container.appendChild(this.video);
      this.video.muted = options.muted;
      players.push(this);
      options.customType.m3u8(this.video, options.url, this);
    }
    on(event: string, fn: () => void) {
      if (event === "destroy") this.destroyed.push(fn);
    }
    destroy() {
      this.destroyed.forEach((fn) => fn());
      this.video.remove();
    }
  }
  return { hls, players, MockHls, MockArtplayer };
});

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("hls.js", () => ({ default: mocks.MockHls }));
vi.mock("artplayer", () => ({ default: mocks.MockArtplayer }));

const angle = { key: "1", name: "教师画面", playUrl: "https://jxxk.szu.edu.cn/a.m3u8?sign=old" };
const fresh = "https://jxxk.szu.edu.cn/a.m3u8?sign=new";

function renderTile(props: Partial<Parameters<typeof PlayerTile>[0]> = {}) {
  const refreshUrl = vi.fn(async () => fresh);
  const all = {
    angle,
    groupId: "live-1",
    isLive: false,
    subtitleUrl: null,
    primary: true,
    refreshUrl,
    ...props,
  };
  const view = render(<PlayerTile {...all} />);
  return { ...view, props: all, refreshUrl };
}

const latestHls = () => mocks.hls[mocks.hls.length - 1];
const latestPlayer = () => mocks.players[mocks.players.length - 1];
const advance = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));

beforeEach(() => {
  vi.useFakeTimers();
  localStorage.clear();
  mocks.hls.length = 0;
  mocks.players.length = 0;
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("PlayerTile 自动恢复", () => {
  it.each([true, false])("直播机位换名后继承原播放状态 playing=%s", async (playing) => {
    const { rerender, props } = renderTile({ isLive: true });
    const video = latestPlayer().video;
    fireEvent.canPlay(video);
    Object.defineProperty(video, "paused", { value: !playing });
    act(() => latestHls().fail("manifestLoadError", 502));
    rerender(<PlayerTile {...props} angle={{ key: "备用", name: "备用", playUrl: fresh }} />);
    expect(latestHls().url).toBe(toMediaUrl(fresh));
    fireEvent.canPlay(latestPlayer().video);
    expect(latestPlayer().play).toHaveBeenCalledTimes(playing ? 1 : 0);
    await advance(REBUILD_DELAYS_MS[0]);
    expect(mocks.players).toHaveLength(2);
  });

  it("分片与解码错误先就地恢复，不重建播放器", () => {
    renderTile();
    act(() => latestHls().fail("fragLoadError", 502));
    expect(latestHls().startLoad).toHaveBeenCalledTimes(1);
    act(() => latestHls().fail("bufferStalledError", undefined, "mediaError"));
    expect(latestHls().recoverMediaError).toHaveBeenCalledTimes(1);
    expect(mocks.players).toHaveLength(1);
  });

  it("签名过期立即静默换地址重建，可播放后撤下提示", async () => {
    const { refreshUrl } = renderTile();
    act(() => latestHls().fail("fragLoadError", 403));
    expect(screen.getByRole("status")).toHaveTextContent("正在重新连接（1/5）");
    await advance(0);
    expect(refreshUrl).toHaveBeenCalledWith("1");
    expect(mocks.players).toHaveLength(2);
    expect(latestHls().url).toBe(toMediaUrl(fresh));
    fireEvent(latestPlayer().video, new Event("canplay"));
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
  });

  it("退避用尽后提示断流，支持手动重试并保持低频自动重试", async () => {
    renderTile();
    for (const delay of REBUILD_DELAYS_MS) {
      act(() => latestHls().fail("manifestLoadError", 502));
      await advance(delay);
    }
    act(() => latestHls().fail("manifestLoadError", 502));
    expect(screen.getByRole("status")).toHaveTextContent("学校巡课系统暂时断流");
    const built = mocks.players.length;
    await advance(OUTAGE_RETRY_MS);
    expect(mocks.players).toHaveLength(built + 1);

    act(() => latestHls().fail("manifestLoadError", 502));
    await act(async () => {
      fireEvent.click(screen.getByLabelText("重试教师画面"));
    });
    expect(mocks.players).toHaveLength(built + 2);
  });

  it("播放进度长时间停滞时先重启拉流，再带断点重建", async () => {
    renderTile();
    const video = latestPlayer().video;
    Object.defineProperty(video, "paused", { value: false });
    video.currentTime = 42;
    await advance(1000);
    await advance(16_000);
    expect(latestHls().startLoad).toHaveBeenCalledTimes(1);
    await advance(16_000);
    expect(mocks.players).toHaveLength(2);
  });

  it("卸载后不再重建", async () => {
    const { unmount } = renderTile();
    act(() => latestHls().fail("manifestLoadError", 502));
    unmount();
    await advance(OUTAGE_RETRY_MS);
    expect(mocks.players).toHaveLength(1);
  });

  it("接任主画面时恢复声音，晚到的字幕补挂到已有播放器", () => {
    const { rerender, props } = renderTile({ primary: false });
    expect(latestPlayer().video.muted).toBe(true);
    rerender(<PlayerTile {...props} primary subtitleUrl="blob:sub" />);
    expect(latestPlayer().video.muted).toBe(false);
    expect(latestPlayer().subtitle.switch).toHaveBeenCalledWith("blob:sub", expect.anything());
    expect(mocks.players).toHaveLength(1);
  });
});
