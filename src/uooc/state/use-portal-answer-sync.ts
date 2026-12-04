import { useEffect, useRef } from "react";
import { listen } from "@tauri-apps/api/event";
import type { QuizAnswers } from "./types";

export interface PortalAnswerSyncOptions {
  cid?: string;
  taskId?: string;
  enabled: boolean;
  onAnswers: (answers: QuizAnswers) => void;
}

/**
 * 监听官网答卷页回传的作答改动（由 Rust 侧轮询注入脚本后经
 * `uooc-portal-answers` 事件推送），用于把官网页面上的修改实时同步到软件侧。
 */
export function usePortalAnswerSync({
  cid,
  taskId,
  enabled,
  onAnswers,
}: PortalAnswerSyncOptions): void {
  const onAnswersRef = useRef(onAnswers);
  onAnswersRef.current = onAnswers;

  useEffect(() => {
    if (!enabled || !cid || !taskId) return;
    let stopped = false;
    let unlistenFn: (() => void) | undefined;

    void listen<{ cid: string; taskId: string; answers: QuizAnswers }>(
      "uooc-portal-answers",
      (event) => {
        if (stopped) return;
        if (event.payload.cid !== cid || event.payload.taskId !== taskId) return;
        if (!event.payload.answers) return;
        onAnswersRef.current(event.payload.answers);
      },
    )
      .then((unlisten) => {
        if (stopped) unlisten();
        else unlistenFn = unlisten;
      })
      .catch(() => {});

    return () => {
      stopped = true;
      unlistenFn?.();
    };
  }, [enabled, cid, taskId]);
}
