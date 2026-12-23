import { Button, Dialog } from "material/react";
import { createPortal } from "react-dom";
import { Banner } from "../../ui";
import type { QuizAnswers, QuizQuestion } from "../state/types";
import type { McpAnswerReview, McpBufferState } from "../state/use-mcp-answer-buffer";

function formatAnswer(q: QuizQuestion, values: string[] | undefined): string {
  if (!values || values.length === 0) return "未作答";
  return values
    .map((value) => {
      const opt = q.options.find((o) => o.id === value);
      return opt ? `${opt.id}. ${opt.text}` : value;
    })
    .join("；");
}

export interface McpAnswerReviewDialogProps {
  open: boolean;
  questions: QuizQuestion[];
  currentAnswers: QuizAnswers;
  buffer: McpBufferState;
  onClose: () => void;
  busy?: boolean;
  onApply: () => void;
  onDiscard: () => void;
}

export function McpAnswerReviewDialog({
  open,
  questions,
  currentAnswers,
  buffer,
  onClose,
  onApply,
  onDiscard,
  busy = false,
}: McpAnswerReviewDialogProps) {
  if (!open || typeof document === "undefined") return null;
  const reviewByQid = new Map<string, McpAnswerReview>(
    buffer.reviews.map((r) => [r.questionId, r]),
  );
  const changed = Object.entries(buffer.answers)
    .filter(([qid, answer]) => {
      const current = currentAnswers[qid] ?? [];
      return answer.join("|") !== current.join("|");
    })
    .map(([qid, answer]) => ({ qid, answer }));
  const questionByQid = new Map(questions.map((q) => [q.id, q]));

  return createPortal(
    <Dialog
      open={open}
      headline="应用 Agent 通过 MCP 提交的修改"
      className="max-w-3xl"
      onClose={onClose}
    >
      <div className="grid gap-3 p-4 text-sm max-h-[65vh] overflow-y-auto">
        <Banner status="info">
          <Banner.Description>
            共 {Object.keys(buffer.answers).length} 题建议，其中 {changed.length} 题与当前作答不同。
            应用后仍按「AI 智能答题」同级优先级合并，不会覆盖你手选或题库锁定的答案。
          </Banner.Description>
        </Banner>
        {Object.entries(buffer.answers).map(([qid, answer]) => {
          const q = questionByQid.get(qid);
          if (!q) return null;
          const current = currentAnswers[qid] ?? [];
          const isChanged = answer.join("|") !== current.join("|");
          const review = reviewByQid.get(qid);
          return (
            <div
              key={qid}
              className="rounded-inner border border-separator/50 bg-surface/40 p-3 grid gap-1.5"
            >
              <div className="font-medium">
                {q.text.length > 160 ? `${q.text.slice(0, 160)}…` : q.text}
              </div>
              <div className="text-xs text-muted">当前：{formatAnswer(q, current)}</div>
              <div className={isChanged ? "text-xs font-medium" : "text-xs text-muted"}>
                建议：{formatAnswer(q, answer)}
                {isChanged ? "（有变化）" : "（一致）"}
              </div>
              {review?.message && <div className="text-xs text-muted">理由：{review.message}</div>}
            </div>
          );
        })}
      </div>
      <div slot="actions" className="flex justify-end gap-2">
        <Button variant="tonal" disabled={busy} onClick={onDiscard}>
          撤销
        </Button>
        <Button variant="filled" disabled={busy} onClick={onApply}>
          应用修改
        </Button>
      </div>
    </Dialog>,
    document.body,
  );
}
