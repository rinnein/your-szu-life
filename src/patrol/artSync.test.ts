/** @vitest-environment jsdom */

import { describe, expect, it, vi } from "vite-plus/test";
import type Artplayer from "artplayer";
import { createSyncPlugin, setSyncStalled } from "./artSync";

function join(group: string) {
  const video = document.createElement("video");
  Object.defineProperty(video, "readyState", { value: 4 });
  const destroyed: (() => void)[] = [];
  const art = {
    video,
    play: vi.fn(async () => {}),
    pause: vi.fn(),
    on: (event: string, fn: () => void) => {
      if (event === "destroy") destroyed.push(fn);
    },
  } as unknown as Artplayer;
  createSyncPlugin(group)(art);
  return { art, video, destroy: () => destroyed.forEach((fn) => fn()) };
}

const tick = (video: HTMLVideoElement, time: number) => {
  video.currentTime = time;
  video.dispatchEvent(new Event("timeupdate"));
};

describe("artSync 卡顿隔离", () => {
  it("基准卡顿后切换基准，恢复时向组内进度看齐", () => {
    const first = join("g1");
    const second = join("g1");
    tick(first.video, 100);
    setSyncStalled(first.art, true);
    tick(second.video, 130);
    expect(second.video.currentTime).toBe(130);

    first.video.dispatchEvent(new Event("seeked"));
    expect(second.video.currentTime).toBe(130);

    expect(setSyncStalled(first.art, false)).toBe(true);
    expect(first.video.currentTime).toBe(130);
    first.destroy();
    second.destroy();
  });
});

describe("artSync 与 ArtPlayer 的插件约定", () => {
  it("暂停在起点时新机位继承倍速并保持暂停", () => {
    const first = join("start");
    first.video.playbackRate = 2;
    first.video.dispatchEvent(new Event("ratechange"));
    const second = join("start");
    expect(second.video.playbackRate).toBe(2);
    expect(second.art.play).not.toHaveBeenCalled();
    first.destroy();
    second.destroy();
  });

  it("插件函数被调用即完成挂载，暂停会同步到其它画面", () => {
    const first = join("g2");
    const second = join("g2");
    Object.defineProperty(second.video, "paused", { value: false });
    first.video.dispatchEvent(new Event("pause"));
    expect(second.art.pause).toHaveBeenCalled();
    first.destroy();
    second.destroy();
  });
});
