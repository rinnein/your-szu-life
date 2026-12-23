import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { invoke } from "@tauri-apps/api/core";
import type { QaReview, QuizAnswers } from "./types";

export type McpAnswerReview = QaReview;

export interface McpBufferChange {
  questionId: string;
  answer: string[];
  review?: McpAnswerReview | null;
}

export interface McpBufferEvent {
  cid: string;
  taskId: string;
  revision: number;
  changes: McpBufferChange[];
}

export interface McpBufferState {
  revision: number;
  answers: QuizAnswers;
  reviews: McpAnswerReview[];
}

export interface McpBufferSnapshot {
  cid: string;
  taskId: string;
  revision: number;
  answers: QuizAnswers;
  reviews: McpAnswerReview[];
}

function mergeBuffer(prev: McpBufferState | null, event: McpBufferEvent): McpBufferState {
  const answers: QuizAnswers = { ...prev?.answers };
  const reviews: McpAnswerReview[] = [...(prev?.reviews ?? [])];
  for (const change of event.changes) {
    answers[change.questionId] = change.answer;
    const idx = reviews.findIndex((r) => r.questionId === change.questionId);
    if (change.review) {
      if (idx >= 0) reviews[idx] = change.review;
      else reviews.push(change.review);
    } else if (idx >= 0) {
      reviews.splice(idx, 1);
    }
  }
  return { revision: event.revision, answers, reviews };
}

/** 监听 MCP 建议答案缓冲区事件，按当前试卷过滤并在 revision 变化时重新渲染。 */
export function useMcpAnswerBuffer({
  cid,
  taskId,
  enabled,
}: {
  cid?: string;
  taskId?: string;
  enabled: boolean;
}): McpBufferState | null {
  const [buffer, setBuffer] = useState<McpBufferState | null>(null);

  useEffect(() => {
    if (!enabled || !cid || !taskId) {
      setBuffer(null);
      return;
    }
    let stopped = false;
    let unlistenFn: (() => void) | undefined;
    void listen<McpBufferEvent>("uooc-mcp-answer-buffer", (event) => {
      if (stopped) return;
      if (event.payload.cid !== cid || event.payload.taskId !== taskId) return;
      setBuffer((prev) => mergeBuffer(prev, event.payload));
    })
      .then((unlisten) => {
        if (stopped) unlisten();
        else unlistenFn = unlisten;
      })
      .catch(() => {});
    void invoke<McpBufferSnapshot[]>("uooc_get_exam_answer_buffer", { cid, taskId })
      .then((list) => {
        if (stopped) return;
        const snapshot = list[0];
        if (snapshot) {
          setBuffer((prev) =>
            prev && prev.revision >= snapshot.revision
              ? prev
              : {
                  revision: snapshot.revision,
                  answers: snapshot.answers ?? {},
                  reviews: snapshot.reviews ?? [],
                },
          );
        }
      })
      .catch(() => {});
    return () => {
      stopped = true;
      unlistenFn?.();
    };
  }, [enabled, cid, taskId]);

  return buffer;
}

export async function clearMcpAnswerBuffer(cid: string, taskId: string): Promise<void> {
  await invoke("uooc_clear_exam_answer_buffer", { cid, taskId });
}
