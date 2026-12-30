import { useCallback, useEffect, useRef, useState } from "react";
import { Button, LoadingIndicator } from "material/react";
import Artplayer from "artplayer";
import Hls from "hls.js";
import { createSyncPlugin, setSyncStalled } from "./artSync";
import { mediaLoaderConfig, toMediaUrl } from "./mediaLoader";
import { loadPlayerSettings, savePlayerSettings } from "./playerSettings";
import type { Angle } from "./useWatchSources";

/** 重建退避序列；用尽后视为上游断流，按 OUTAGE_RETRY_MS 低频自动重试。 */
export const REBUILD_DELAYS_MS = [1000, 2000, 4000, 8000, 16000];
export const OUTAGE_RETRY_MS = 60_000;
/** 播放进度停滞多久后：隔离同步 → 重启拉流 → 重建播放器。 */
const STALL_ISOLATE_MS = 3000;
const STALL_RESTART_MS = 15_000;
const STALL_REBUILD_MS = 30_000;
/** 稳定播放超过该时长后，重试次数清零。 */
const HEALTHY_RESET_MS = 30_000;

type TileStatus =
  | { type: "ok" }
  | { type: "buffering" }
  | { type: "reconnecting"; attempt: number }
  | { type: "outage" }
  | { type: "unsupported" };

interface HlsHandlers {
  onFatal: (expired: boolean) => void;
  onProgress: () => void;
  onUnsupported: () => void;
}

/** video 元素到其 hls.js 实例的关联，用于切换/卸载时释放。 */
const hlsInstances = new WeakMap<HTMLVideoElement, Hls>();

/** 把媒体地址交给 hls.js（或原生 HLS）播放，可恢复的致命错误先就地处理。 */
function attachHls(
  video: HTMLVideoElement,
  url: string,
  art: Artplayer,
  startPosition: number,
  handlers: HlsHandlers,
): void {
  if (Hls.isSupported()) {
    hlsInstances.get(video)?.destroy();
    const hls = new Hls({
      enableWorker: true,
      ...(startPosition > 0 ? { startPosition } : {}),
      ...mediaLoaderConfig(),
    });
    let restarted = false;
    let mediaRecovered = false;
    hls.loadSource(url);
    hls.attachMedia(video);
    hls.on(Hls.Events.FRAG_BUFFERED, () => {
      restarted = false;
      mediaRecovered = false;
      handlers.onProgress();
    });
    hls.on(Hls.Events.ERROR, (_event, data) => {
      if (!data.fatal) return;
      const expired = data.response?.code === 401 || data.response?.code === 403;
      if (data.type === Hls.ErrorTypes.MEDIA_ERROR && !mediaRecovered) {
        mediaRecovered = true;
        hls.recoverMediaError();
        return;
      }
      // startLoad 只能续拉分片；播放列表级失败需要重建。
      if (
        data.type === Hls.ErrorTypes.NETWORK_ERROR &&
        data.details.startsWith("frag") &&
        !expired &&
        !restarted
      ) {
        restarted = true;
        hls.startLoad();
        return;
      }
      handlers.onFatal(expired);
    });
    hlsInstances.set(video, hls);
    art.on("destroy", () => hls.destroy());
  } else if (video.canPlayType("application/vnd.apple.mpegurl")) {
    video.src = url;
    video.addEventListener("error", () => handlers.onFatal(false));
  } else {
    handlers.onUnsupported();
  }
}

export function PlayerTile({
  angle,
  groupId,
  isLive,
  subtitleUrl,
  primary,
  refreshUrl,
}: {
  angle: Angle;
  /** 同步组：同一课次内的全部码流实例共享进度。 */
  groupId: string;
  isLive: boolean;
  subtitleUrl: string | null;
  /** 主画面：唯一有声的实例。 */
  primary: boolean;
  refreshUrl: (key: string) => Promise<string | null>;
}) {
  const containerRef = useRef<HTMLDivElement>(null);
  const artRef = useRef<Artplayer | null>(null);
  const [generation, setGeneration] = useState(0);
  const [status, setStatus] = useState<TileStatus>({ type: "ok" });

  const urlRef = useRef(angle.playUrl);
  const sourceRef = useRef(angle);
  sourceRef.current = angle;
  const subtitleRef = useRef(subtitleUrl);
  subtitleRef.current = subtitleUrl;
  const appliedSubtitleRef = useRef<string | null>(null);
  const primaryRef = useRef(primary);
  const wasPrimaryRef = useRef(primary);
  primaryRef.current = primary;
  const refreshUrlRef = useRef(refreshUrl);
  refreshUrlRef.current = refreshUrl;

  const resumeRef = useRef({ position: 0, playing: false, muted: null as boolean | null });
  const attemptRef = useRef(0);
  const healthySinceRef = useRef<number | null>(null);
  const timerRef = useRef<number | undefined>(undefined);
  const recoveringRef = useRef(false);
  const epochRef = useRef(0);

  const rebuild = useCallback(
    async (renewUrl: boolean) => {
      const epoch = epochRef.current;
      if (renewUrl) {
        const url = await refreshUrlRef.current(angle.key);
        if (epoch !== epochRef.current) return;
        if (url) urlRef.current = url;
      }
      recoveringRef.current = false;
      setGeneration((g) => g + 1);
    },
    [angle.key],
  );

  const scheduleRebuild = useCallback(
    (expired: boolean) => {
      if (recoveringRef.current) return;
      recoveringRef.current = true;
      const healthySince = healthySinceRef.current;
      if (healthySince !== null && Date.now() - healthySince > HEALTHY_RESET_MS) {
        attemptRef.current = 0;
      }
      healthySinceRef.current = null;
      const art = artRef.current;
      if (art) {
        setSyncStalled(art, true);
        hlsInstances.get(art.video as HTMLVideoElement)?.stopLoad();
      }
      const attempt = ++attemptRef.current;
      const exhausted = attempt > REBUILD_DELAYS_MS.length;
      setStatus(exhausted ? { type: "outage" } : { type: "reconnecting", attempt });
      // 签名过期立即换地址；反复失败时也换，覆盖不以 401/403 表现的过期。
      const delay =
        expired && attempt === 1 ? 0 : (REBUILD_DELAYS_MS[attempt - 1] ?? OUTAGE_RETRY_MS);
      timerRef.current = window.setTimeout(() => void rebuild(expired || attempt > 1), delay);
    },
    [rebuild],
  );

  const retryNow = () => {
    window.clearTimeout(timerRef.current);
    epochRef.current += 1;
    attemptRef.current = 1;
    setStatus({ type: "reconnecting", attempt: 1 });
    void rebuild(true);
  };

  useEffect(() => {
    // 只在槽位接替新机位时重置地址，其他机位换签不打断当前播放。
    urlRef.current = sourceRef.current.playUrl;
    return () => {
      epochRef.current += 1;
      window.clearTimeout(timerRef.current);
      recoveringRef.current = false;
    };
  }, [angle.key]);

  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;
    const settings = loadPlayerSettings();
    const resume = resumeRef.current;
    const subtitle = subtitleRef.current;
    appliedSubtitleRef.current = subtitle;
    let lastProgress = Date.now();
    let restarted = false;
    // 可播放之前不参与同步，避免起播定位把其它画面带偏。
    let stalled = true;
    let ready = false;

    const markHealthy = () => {
      lastProgress = Date.now();
      restarted = false;
      if (recoveringRef.current || !ready) return false;
      healthySinceRef.current ??= Date.now();
      const followed = stalled && artRef.current ? setSyncStalled(artRef.current, false) : false;
      stalled = false;
      setStatus((old) => (old.type === "ok" ? old : { type: "ok" }));
      return followed;
    };

    const art = new Artplayer({
      container,
      url: toMediaUrl(urlRef.current),
      type: "m3u8",
      isLive,
      customType: {
        m3u8: (video: HTMLVideoElement, url: string, player: Artplayer) => {
          attachHls(video, url, player, isLive ? 0 : resume.position, {
            onFatal: scheduleRebuild,
            onProgress: markHealthy,
            onUnsupported: () => setStatus({ type: "unsupported" }),
          });
        },
      },
      ...(subtitle ? { subtitle: { url: subtitle, type: "vtt", encoding: "utf-8" } } : {}),
      // 各路直播流的时间轴互不对齐，仅回放做多画面同步。
      plugins: isLive ? [] : [createSyncPlugin(groupId)],
      theme: "var(--mtrl-sys-color-primary)",
      volume: 0.7,
      // 直播加入必须先静音；回放按持久化默认（其余画面始终静音）。
      muted: resume.muted ?? (isLive || !primaryRef.current || settings.muted),
      setting: true,
      aspectRatio: true,
      fullscreen: true,
      fullscreenWeb: true,
      lock: false,
      pip: true,
    });
    artRef.current = art;
    setSyncStalled(art, true);

    const video = art.video as HTMLVideoElement;
    const onCanPlay = () => {
      if (ready || recoveringRef.current) return;
      ready = true;
      // 组内有基准时跟随其播放状态，否则恢复自己中断前的状态。
      if (!markHealthy() && resume.playing) void art.play()?.catch(() => {});
    };
    const onPlaying = () => markHealthy();
    const onWaiting = () => {
      if (!recoveringRef.current) {
        setStatus((old) => (old.type === "ok" ? { type: "buffering" } : old));
      }
    };
    // 主画面（有声实例）的静音/倍速变化写入持久化设置。
    const onVolumeChange = () => {
      if (primaryRef.current) {
        savePlayerSettings({ muted: video.muted, rate: video.playbackRate });
      }
    };
    video.addEventListener("canplay", onCanPlay);
    video.addEventListener("playing", onPlaying);
    video.addEventListener("seeked", onPlaying);
    video.addEventListener("waiting", onWaiting);
    video.addEventListener("volumechange", onVolumeChange);

    let lastTime = video.currentTime;
    const watchdog = window.setInterval(() => {
      if (recoveringRef.current) return;
      const now = Date.now();
      if (video.paused || video.ended || video.currentTime !== lastTime) {
        const advanced = !video.paused && video.currentTime !== lastTime;
        lastTime = video.currentTime;
        lastProgress = now;
        if (advanced) markHealthy();
        return;
      }
      const idle = now - lastProgress;
      if (idle >= STALL_REBUILD_MS) {
        scheduleRebuild(false);
        return;
      }
      if (idle >= STALL_ISOLATE_MS && !video.seeking) {
        stalled = true;
        setSyncStalled(art, true);
        setStatus((old) => (old.type === "ok" ? { type: "buffering" } : old));
      }
      if (idle >= STALL_RESTART_MS && !restarted) {
        restarted = true;
        hlsInstances.get(video)?.startLoad();
      }
    }, 1000);

    return () => {
      window.clearInterval(watchdog);
      // 失败的重建没有进度，保留上一次的断点。
      resumeRef.current = {
        position: video.currentTime > 0 ? video.currentTime : resume.position,
        playing: ready || video.currentTime > 0 ? !video.paused : resume.playing,
        muted: video.muted,
      };
      video.removeEventListener("canplay", onCanPlay);
      video.removeEventListener("playing", onPlaying);
      video.removeEventListener("seeked", onPlaying);
      video.removeEventListener("waiting", onWaiting);
      video.removeEventListener("volumechange", onVolumeChange);
      setSyncStalled(art, true);
      artRef.current = null;
      art.destroy(false);
    };
  }, [generation, groupId, isLive, scheduleRebuild]);

  // 字幕晚于播放器到达时补挂。
  useEffect(() => {
    const art = artRef.current;
    if (!art || !subtitleUrl || appliedSubtitleRef.current === subtitleUrl) return;
    appliedSubtitleRef.current = subtitleUrl;
    void art.subtitle.switch(subtitleUrl, { type: "vtt", encoding: "utf-8" });
    art.subtitle.show = true;
  }, [subtitleUrl, generation]);

  // 原主画面被隐藏后，接任者恢复持久化的声音设置。
  useEffect(() => {
    if (primary === wasPrimaryRef.current) return;
    wasPrimaryRef.current = primary;
    const video = artRef.current?.video as HTMLVideoElement | undefined;
    if (video) video.muted = !primary || loadPlayerSettings().muted;
  }, [primary]);

  return (
    <div className="relative overflow-hidden rounded-2xl bg-surface-container">
      <div ref={containerRef} className="w-full aspect-video" />
      <span className="absolute left-2 top-2 z-10 rounded bg-black/60 px-1.5 py-0.5 text-[10px] text-white pointer-events-none">
        {angle.name}
        {primary && " 🔊"}
      </span>
      {status.type === "buffering" || status.type === "reconnecting" ? (
        <div
          role="status"
          className="absolute right-2 top-2 z-30 flex items-center gap-1.5 rounded bg-black/60 px-2 py-1 text-xs text-white pointer-events-none"
        >
          <LoadingIndicator size={12} />
          {status.type === "buffering"
            ? "缓冲中…"
            : `正在重新连接（${status.attempt}/${REBUILD_DELAYS_MS.length}）…`}
        </div>
      ) : status.type === "outage" || status.type === "unsupported" ? (
        <div
          role="status"
          className="absolute inset-0 z-30 flex flex-col items-center justify-center gap-1 bg-black/70 p-3 text-center text-xs text-white"
        >
          {status.type === "unsupported" ? (
            <span>当前 WebView 不支持 HLS 播放</span>
          ) : (
            <>
              <span className="text-sm font-medium">学校巡课系统暂时断流</span>
              <span>每分钟自动重试一次，其它画面不受影响</span>
              <Button variant="filled" onClick={retryNow} aria-label={`重试${angle.name}`}>
                立即重试
              </Button>
            </>
          )}
        </div>
      ) : null}
    </div>
  );
}
