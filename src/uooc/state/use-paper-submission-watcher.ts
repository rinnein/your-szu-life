import { useEffect, useRef } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export interface PaperSubmissionWatcherOptions {
  cid?: string;
  taskId?: string;
  enabled: boolean;
  onSubmitted: () => void;
}

const POLL_INTERVAL_MS = 4000;
const MAX_POLLS = 45; // 4s * 45 = 3 分钟

/**
 * 监听官网试卷提交：优先使用后端主动推送的 `uooc-paper-submitted` 事件，
 * 同时按 4 秒间隔查询 `uooc_paper_submitted` 兜底（窗口页面跳转等场景可能
 * 来不及推送）。两者命中任一即触发一次 `onSubmitted`，并停止监听与轮询。
 */
export function usePaperSubmissionWatcher({
  cid,
  taskId,
  enabled,
  onSubmitted,
}: PaperSubmissionWatcherOptions): void {
  const onSubmittedRef = useRef(onSubmitted);
  onSubmittedRef.current = onSubmitted;

  useEffect(() => {
    if (!enabled || !cid || !taskId) return;

    let stopped = false;
    let unlistenFn: (() => void) | undefined;
    let timer: ReturnType<typeof setInterval> | undefined;
    let ticks = 0;

    const stop = () => {
      if (stopped) return;
      stopped = true;
      if (timer !== undefined) clearInterval(timer);
      unlistenFn?.();
    };

    const submitted = () => {
      if (stopped) return;
      stop();
      onSubmittedRef.current();
    };

    void listen<{ cid: string; taskId: string }>("uooc-paper-submitted", (event) => {
      if (stopped) return;
      if (event.payload.cid === cid && event.payload.taskId === taskId) submitted();
    })
      .then((unlisten) => {
        if (stopped) unlisten();
        else unlistenFn = unlisten;
      })
      .catch(() => {});

    timer = setInterval(() => {
      if (stopped) return;
      ticks += 1;
      void invoke<boolean>("uooc_paper_submitted", { cid, taskId })
        .then((isSubmitted) => {
          if (isSubmitted) submitted();
          else if (ticks >= MAX_POLLS) stop();
        })
        .catch(() => {
          if (ticks >= MAX_POLLS) stop();
        });
    }, POLL_INTERVAL_MS);

    return stop;
  }, [enabled, cid, taskId]);
}
