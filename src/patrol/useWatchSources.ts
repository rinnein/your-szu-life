import { useCallback, useEffect, useRef, useState } from "react";
import {
  lessonStreams,
  liveStream,
  playUrls,
  subtitle as fetchSubtitle,
  type JxxkLessonStreams,
  type JxxkLiveStreamSource,
  type JxxkPlayUrlScreen,
} from "./api";

/** 统一的画面描述：每个码流一个 ArtPlayer 实例。 */
export interface Angle {
  key: string;
  name: string;
  playUrl: string;
}

/** 同一时间窗内的多路画面共用一次换签请求。 */
const URL_REFRESH_WINDOW_MS = 10_000;

/** 上一次选择的码流（streamNo 列表），跨选集记忆。 */
const LAST_STREAMS_KEY = "jxxk-last-streams";
function loadLastStreams(): string[] {
  try {
    const raw = localStorage.getItem(LAST_STREAMS_KEY);
    const parsed = raw ? (JSON.parse(raw) as unknown) : [];
    return Array.isArray(parsed) ? parsed.filter((v): v is string => typeof v === "string") : [];
  } catch {
    return [];
  }
}
function saveLastStreams(keys: string[]): void {
  try {
    localStorage.setItem(LAST_STREAMS_KEY, JSON.stringify(keys));
  } catch {
    // 忽略持久化失败
  }
}

function screenAngles(screens: JxxkPlayUrlScreen[]): Angle[] {
  return screens
    .filter((screen) => Boolean(screen.playUrl))
    .map((screen) => ({
      key: screen.streamNo || screen.streamLabel || screen.streamName || "main",
      name: screen.streamName || "画面",
      playUrl: screen.playUrl,
    }));
}

async function liveAngles(liveId: string): Promise<Angle[]> {
  // 1. 优先尝试直播流接口
  try {
    const sources = await liveStream(liveId);
    if (sources.length > 0) {
      return sources.map((source: JxxkLiveStreamSource, index) => ({
        key: source.label || `live-${index}`,
        name: source.label || `直播流 ${index + 1}`,
        playUrl: source.url,
      }));
    }
  } catch {
    // liveStream 出错时尝试从 playUrls 兜底
  }
  // 2. 兜底：录播主机在课堂直播进行中时，也会实时生成各画面的 HLS 直播切片（playUrls）
  try {
    return screenAngles(await playUrls(liveId));
  } catch {
    return [];
  }
}

/** 默认显示集合：上一次的码流选择 ∩ 当前可用；无记录时用三路实拍。 */
function initialVisible(list: Angle[]): string[] {
  const last = loadLastStreams().filter((k) => list.some((a) => a.key === k));
  if (last.length > 0) return last;
  const fallback = list.filter((a) => a.key !== "0");
  return (fallback.length > 0 ? fallback : list.slice(0, 1)).map((a) => a.key);
}

// 机位名随直播源变化，播放器槽位在换源时保持稳定。
interface PlayerSlot {
  key: string;
  id: number;
}

function initialSlots(list: Angle[]): PlayerSlot[] {
  return initialVisible(list).map((key, id) => ({ key, id }));
}

/** 播放页的数据侧：画面地址、录像元数据、可见画面与字幕。 */
export function useWatchSources(liveId: string, isLive: boolean) {
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [streams, setStreams] = useState<JxxkLessonStreams | null>(null);
  const [angles, setAngles] = useState<Angle[]>([]);
  const [slots, setSlots] = useState<PlayerSlot[]>([]);
  const [subtitleUrl, setSubtitleUrl] = useState<string | null>(null);
  const [retryToken, setRetryToken] = useState(0);
  const subtitleTextRef = useRef<string | null>(null);
  const urlRefreshRef = useRef<{ liveId: string; at: number; list: Promise<Angle[]> } | null>(null);

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    setError(null);
    setAngles([]);
    setStreams(null);
    setSlots([]);
    (async () => {
      try {
        if (isLive) {
          const list = await liveAngles(liveId);
          if (cancelled) return;
          if (list.length === 0) {
            setError("当前暂未检测到可用直播信号，请稍后刷新重试");
            return;
          }
          setAngles(list);
          setSlots(initialSlots(list));
          // 尽最大努力尝试加载录像元数据（非阻塞，失败静默忽略）
          void lessonStreams(liveId)
            .then((info) => {
              if (!cancelled) setStreams(info);
            })
            .catch(() => {
              // 直播尚未结束时无录像属正常情况，静默跳过
            });
        } else {
          const [info, screens] = await Promise.all([lessonStreams(liveId), playUrls(liveId)]);
          if (cancelled) return;
          setStreams(info);
          const list = screenAngles(screens);
          setAngles(list);
          setSlots(initialSlots(list));
        }
      } catch (err) {
        if (!cancelled) setError(String(err));
      } finally {
        if (!cancelled) setLoading(false);
      }
    })();
    return () => {
      cancelled = true;
      urlRefreshRef.current = null;
    };
  }, [liveId, isLive, retryToken]);

  // 字幕：平台生成的 WebVTT（protect 接口），转 blob URL 交给播放器。
  useEffect(() => {
    if (isLive || !streams?.mediaVideoId) return;
    let cancelled = false;
    let url: string | null = null;
    void fetchSubtitle(streams.mediaVideoId)
      .then((vtt) => {
        if (cancelled || !vtt.startsWith("WEBVTT")) return;
        subtitleTextRef.current = vtt;
        url = URL.createObjectURL(new Blob([vtt], { type: "text/vtt" }));
        setSubtitleUrl(url);
      })
      .catch(() => {
        // 无字幕属正常情况，静默跳过。
      });
    return () => {
      cancelled = true;
      if (url) URL.revokeObjectURL(url);
      subtitleTextRef.current = null;
      setSubtitleUrl(null);
    };
  }, [streams?.mediaVideoId, isLive]);

  /** 静默换取带新签名的播放地址，不触碰页面级加载状态。 */
  const refreshUrl = useCallback(
    async (key: string): Promise<string | null> => {
      let shared = urlRefreshRef.current;
      if (!shared || shared.liveId !== liveId || Date.now() - shared.at > URL_REFRESH_WINDOW_MS) {
        const list = isLive ? liveAngles(liveId) : playUrls(liveId).then(screenAngles);
        shared = { liveId, at: Date.now(), list };
        urlRefreshRef.current = shared;
      }
      try {
        const list = await shared.list;
        if (urlRefreshRef.current !== shared || list.length === 0) return null;
        const url = list.find((angle) => angle.key === key)?.playUrl;
        if (isLive && !url) {
          // 保留同名画面，优先用已保存的机位补位，其余按接口顺序补齐。
          const fallback = [
            ...new Set([...initialVisible(list), ...list.map((angle) => angle.key)]),
          ];
          setAngles(list);
          setSlots((current) => {
            const replacements = fallback.filter((k) => !current.some((slot) => slot.key === k));
            return current.flatMap((slot) => {
              if (list.some((angle) => angle.key === slot.key)) return [slot];
              const replacement = replacements.shift();
              return replacement ? [{ ...slot, key: replacement }] : [];
            });
          });
          return null;
        }
        if (!url) return null;
        setAngles((old) =>
          old.map((angle) => (angle.key === key ? { ...angle, playUrl: url } : angle)),
        );
        return url;
      } catch {
        return null;
      }
    },
    [liveId, isLive],
  );

  const toggleVisible = useCallback((key: string, checked: boolean) => {
    setSlots((prev) => {
      if (checked && prev.some((slot) => slot.key === key)) return prev;
      const next = checked
        ? [...prev, { key, id: (prev[prev.length - 1]?.id ?? -1) + 1 }]
        : prev.filter((slot) => slot.key !== key);
      if (next.length === 0) return prev;
      saveLastStreams(next.map((slot) => slot.key));
      return next;
    });
  }, []);

  const reload = useCallback(() => setRetryToken((t) => t + 1), []);

  return {
    loading,
    error,
    streams,
    angles,
    slots,
    visible: slots.map((slot) => slot.key),
    subtitleUrl,
    subtitleTextRef,
    refreshUrl,
    toggleVisible,
    reload,
  };
}
