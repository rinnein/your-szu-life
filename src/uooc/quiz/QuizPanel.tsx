import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  Checkbox,
  Dialog,
  LoadingIndicator,
  Progress,
  Switch,
  TextField,
  Button,
} from "material/react";
import { Banner, Chip, bindField, toast } from "../../ui";
import { LuBot, LuCircleCheck, LuClock, LuDatabase, LuSparkles } from "react-icons/lu";
import { useHtmlTagVisibility } from "./DimmedHtmlText";
import { RichText, countRichImages, plainTextFromRich } from "./RichText";
import { usePaperSubmissionWatcher } from "../state/use-paper-submission-watcher";
import { usePortalAnswerSync } from "../state/use-portal-answer-sync";
import { clearMcpAnswerBuffer, useMcpAnswerBuffer } from "../state/use-mcp-answer-buffer";
import { McpAnswerReviewDialog } from "./McpAnswerReviewDialog";
import type {
  AiSessionEntry,
  QaMatchEvidence,
  QaPrepareProgress,
  QaPrepareResult,
  QuizAnswers,
  QuizQuestion,
  QuizState,
  UoocSnapshot,
} from "../state/types";

export function getQuizCacheKey(
  accountId?: string,
  cid?: string,
  taskId?: string,
  resourceId?: string,
): string {
  return `uooc_quiz_cache_${accountId || "anon"}_${cid || "unknown"}_${taskId || resourceId || "default"}`;
}

export function loadQuizCache(key: string): QuizAnswers | null {
  try {
    if (typeof localStorage === "undefined") return null;
    const raw = localStorage.getItem(key);
    if (!raw) return null;
    return JSON.parse(raw) as QuizAnswers;
  } catch {
    return null;
  }
}

export function saveQuizCache(key: string, answers: QuizAnswers): void {
  try {
    if (typeof localStorage === "undefined") return;
    localStorage.setItem(key, JSON.stringify(answers));
  } catch {
    // Ignore quota or private mode errors
  }
}

export function clearQuizCache(key: string): void {
  try {
    if (typeof localStorage === "undefined") return;
    localStorage.removeItem(key);
  } catch {
    // Ignore
  }
}

export type AnswerSourceKind = "user" | "qa" | "ai" | "user-unlocked";
export interface AnswerSource {
  source: AnswerSourceKind;
  exact?: boolean; // QA exact ID hit
  confidence?: number; // QA similarity 0..1
  reason?: string; // AI per-question reason
  locked?: boolean; // 题库准确匹配后锁定，用户解锁前禁止编辑
}
export type AnswerSourceMap = Record<string, AnswerSource>;

/** 题目是否被题库准确匹配锁定（用户解锁后 source 变为 user-unlocked，不再锁定）。 */
export function isQuestionLocked(qid: string, sources: AnswerSourceMap): boolean {
  return sources[qid]?.locked === true && sources[qid]?.source === "qa";
}

export function getQuizSourcesKey(cacheKey: string): string {
  return `${cacheKey}_sources`;
}

export function loadQuizSources(key: string): AnswerSourceMap {
  try {
    if (typeof localStorage === "undefined") return {};
    const raw = localStorage.getItem(key);
    if (!raw) return {};
    return JSON.parse(raw) as AnswerSourceMap;
  } catch {
    return {};
  }
}

export function saveQuizSources(key: string, sources: AnswerSourceMap): void {
  try {
    if (typeof localStorage === "undefined") return;
    localStorage.setItem(key, JSON.stringify(sources));
  } catch {
    // Ignore quota or private mode errors
  }
}

export function clearQuizSources(key: string): void {
  try {
    if (typeof localStorage === "undefined") return;
    localStorage.removeItem(key);
  } catch {
    // Ignore
  }
}

export const HTML_TAG_REGEX = /<(?:\/?[a-zA-Z][a-zA-Z0-9:-]*(?:\s+[^>]*?)?\/?|!--[\s\S]*?--)>/gi;

export function stripHtml(raw?: string | null): string {
  if (!raw) return "";
  return raw
    .replace(HTML_TAG_REGEX, " ")
    .replace(/&(?:nbsp|ensp|emsp|thinsp);/gi, " ")
    .replace(/&lt;/gi, "<")
    .replace(/&gt;/gi, ">")
    .replace(/&amp;/gi, "&")
    .replace(/&quot;/gi, '"')
    .replace(/&(?:#39|apos);/gi, "'")
    .replace(/&#(\d+);/g, (_, dec) => String.fromCharCode(Number(dec)))
    .replace(/&#x([0-9a-fA-F]+);/gi, (_, hex) => String.fromCharCode(parseInt(hex, 16)))
    .split(/\s+/)
    .join(" ")
    .trim();
}

export function isOptionMatch(opt: { id: string; text: string }, target?: string | null): boolean {
  if (!target) return false;
  const t = target.trim();
  if (!t) return false;

  const tLower = t.toLowerCase();
  const oId = opt.id.trim();
  const oIdLower = oId.toLowerCase();

  // 1. 直接 ID 比对 (如 "A" === "a", "opt_1" === "opt_1")
  if (oIdLower === tLower) return true;

  // 1.1 括号前 ID 比对，如 "B (1983年)" -> "B"
  const beforeParen = t.split(/[(（]/)[0]?.trim();
  if (beforeParen && beforeParen.toLowerCase() === oIdLower) return true;

  // 2. 原始文本匹配
  const oTextTrim = opt.text.trim();
  if (oTextTrim === t || oTextTrim.toLowerCase() === tLower) return true;

  // 3. 去除 HTML 标签后纯文本匹配
  const cleanTarget = stripHtml(t);
  const cleanOpt = stripHtml(opt.text);
  if (cleanOpt.length > 0 && cleanTarget.length > 0) {
    if (cleanOpt === cleanTarget || cleanOpt.toLowerCase() === cleanTarget.toLowerCase()) {
      return true;
    }
  }

  // 4. 剥离前缀序号匹配 (如 "A. 选项内容" vs "选项内容")
  const stripPrefix = (s: string) => s.replace(/^[a-zA-Z0-9][.、:：\s]+/, "").trim();
  const strippedOpt = stripPrefix(cleanOpt);
  const strippedTarget = stripPrefix(cleanTarget);
  if (strippedOpt.length > 0) {
    if (
      strippedOpt === cleanTarget ||
      strippedOpt === strippedTarget ||
      strippedOpt.toLowerCase() === cleanTarget.toLowerCase() ||
      strippedOpt.toLowerCase() === strippedTarget.toLowerCase()
    ) {
      return true;
    }
  }

  // 4.1 选项文本去括号后比对，如 "1983年" vs "1983年 (建校)"
  const cleanTargetBeforeParen = stripHtml(beforeParen);
  if (
    cleanTargetBeforeParen &&
    (cleanOpt === cleanTargetBeforeParen || strippedOpt === cleanTargetBeforeParen)
  ) {
    return true;
  }

  return false;
}

export function findMatchingOptionId(options: { id: string; text: string }[], val: string): string {
  const found = options.find((o) => isOptionMatch(o, val));
  return found ? found.id : val;
}

export function sanitizeAnswersForDraft(
  questions: QuizQuestion[],
  answers: QuizAnswers,
): QuizAnswers {
  const result: QuizAnswers = {};
  for (const q of questions) {
    const vals = answers[q.id];
    if (!vals || vals.length === 0) continue;
    if (q.kind === "text") {
      if (q.blanks <= 1) {
        if (vals[0]?.trim()) result[q.id] = [vals[0].trim()];
      } else if (vals.length === q.blanks && vals.every((v) => v.trim().length > 0)) {
        result[q.id] = vals;
      }
    } else if (q.kind === "subjective") {
      if (vals[0]?.trim()) result[q.id] = [vals[0].trim()];
    } else {
      const valid = vals
        .map((v) => findMatchingOptionId(q.options, v))
        .filter((v) => q.options.some((o) => o.id === v));
      if (valid.length > 0) {
        if (q.kind === "single" && valid.length === 1) {
          result[q.id] = valid;
        } else if (q.kind === "multiple") {
          result[q.id] = valid;
        }
      }
    }
  }
  return result;
}

/**
 * 答案来源优先级：用户解锁 > 题库准确锁定 > 用户手选 > AI > 题库模糊/其它 > 无来源。
 * 数字越大优先级越高；官网同步只能覆盖优先级更低的答案。
 */
export function answerSourceRank(source?: AnswerSource): number {
  if (!source) return 0;
  switch (source.source) {
    case "user-unlocked":
      return 5;
    case "qa":
      return source.locked === true ? 4 : 1;
    case "user":
      return 3;
    case "ai":
      return 2;
    default:
      return 0;
  }
}

/**
 * 按来源优先级合并官网同步回来的答案与本地答案。
 * - 本地为空：直接接受官网答案与来源；
 * - 双方都有答案且相同：保留本地答案与来源；
 * - 冲突：仅当官网来源优先级更高时才覆盖，同分保留本地。
 * 选择题答案值规范化为题目有效 option.id；填空/简答题没有选项，原样保留文本。
 * 不修改入参。
 */
export function mergeAnswersByPriority(
  localAnswers: QuizAnswers,
  localSources: AnswerSourceMap,
  incomingAnswers: QuizAnswers,
  incomingSources: AnswerSourceMap,
  questions: QuizQuestion[],
): { answers: QuizAnswers; sources: AnswerSourceMap } {
  const answers: QuizAnswers = {};
  const sources: AnswerSourceMap = {};
  for (const q of questions) {
    const normalize = (values?: string[]) => {
      const raw = values ?? [];
      // 无选项的填空/简答题：文本答案直接保留，不做选项 ID 过滤。
      if (q.kind === "text" || q.kind === "subjective" || q.options.length === 0) {
        return raw.filter((value) => value.trim().length > 0);
      }
      return raw
        .map((value) => findMatchingOptionId(q.options, value))
        .filter((value) => q.options.some((option) => option.id === value));
    };
    const local = normalize(localAnswers[q.id]);
    const incoming = normalize(incomingAnswers[q.id]);
    const localSource = localSources[q.id];
    // 官网同步回来的答案本身就是权威来源；若 review 没给出来源，按题库标准答案
    // (qa) 处理，并给予高于本地 AI(2)/题库模糊(1)、低于用户手选(3) 的位次，
    // 否则它会输给本地 AI 答案而永远无法纠正。用户解锁 / 题库锁定 / 用户手选
    // 仍在本地保持更高优先级。
    const explicitSource = incomingSources[q.id];
    const incomingSource: AnswerSource | undefined =
      explicitSource ?? (incoming.length > 0 ? { source: "qa" } : undefined);
    const incomingRank = explicitSource
      ? answerSourceRank(explicitSource)
      : incoming.length > 0
        ? 2.5
        : 0;

    if (local.length === 0) {
      if (incoming.length > 0) {
        answers[q.id] = incoming;
        if (incomingSource) sources[q.id] = incomingSource;
      }
      continue;
    }

    const same = local.length === incoming.length && local.every((v, i) => v === incoming[i]);
    if (same || answerSourceRank(localSource) >= incomingRank) {
      answers[q.id] = local;
      if (localSource) sources[q.id] = localSource;
    } else {
      answers[q.id] = incoming;
      if (incomingSource) sources[q.id] = incomingSource;
    }
  }
  return { answers, sources };
}

export function hasAnswersDifferences(a: QuizAnswers, b: QuizAnswers): boolean {
  const keysA = Object.keys(a);
  const keysB = Object.keys(b);
  if (keysA.length !== keysB.length) return true;
  for (const k of keysA) {
    const arrA = a[k] ?? [];
    const arrB = b[k] ?? [];
    if (arrA.length !== arrB.length) return true;
    for (let i = 0; i < arrA.length; i++) {
      if (arrA[i] !== arrB[i]) return true;
    }
  }
  return false;
}

export type QuizReview = {
  questionId: string;
  answers: string[];
  probabilities: Record<string, number>;
  message: string;
};

export function sourceFromReview(review: QuizReview): AnswerSource {
  const exact = review.message.includes("精确命中");
  const match = /相似度\s*(\d+)%/.exec(review.message);
  const confidence = match ? Number(match[1]) / 100 : undefined;
  // AI 判定消息无论是否附带「理由/解析」都必须归为 AI；题库消息按 题库/标准答案/
  // 已确认答案/精确/向量 文案识别。理由字段的有无不能再决定来源类型。
  const isQa =
    !review.message.includes("AI 模型") &&
    (review.message.includes("题库") ||
      review.message.includes("标准答案") ||
      review.message.includes("已确认答案") ||
      exact ||
      confidence !== undefined);
  return {
    source: isQa ? "qa" : "ai",
    ...(exact ? { exact: true } : {}),
    ...(confidence !== undefined ? { confidence } : {}),
  };
}

export interface QuizPanelProps {
  quiz: QuizState;
  dryRun?: boolean;
  weight?: number | null;
  onSnapshot?: (v: UoocSnapshot) => void;
  active?: boolean;
  onClose?: () => void;

  // Custom action overrides (for Exam / Homework / Custom Paper mode)
  isExam?: boolean;
  limitTime?: number; // In minutes, for countdown timer
  onMatchQa?: (
    questions: QuizQuestion[],
  ) => Promise<{ answers: QuizAnswers; reviews: QuizReview[] }>;
  onPrepareQa?: (
    questions: QuizQuestion[],
    onProgress: (p: QaPrepareProgress) => void,
  ) => Promise<QaPrepareResult | void>;
  onSolveAi?: (
    questions: QuizQuestion[],
    onSessionEntry?: (entry: AiSessionEntry) => void,
    wrongOptions?: QuizAnswers,
    qaEvidence?: QaMatchEvidence[],
    /** 题库/用户答案与 AI 答案合并后的完整集合，供调用方全量写回服务端。 */
    allAnswers?: QuizAnswers,
  ) => Promise<{ answers: QuizAnswers; reviews: QuizReview[] }>;
  onSubmit?: (answers: QuizAnswers) => Promise<void>;
  onSaveDraft?: (answers: QuizAnswers) => Promise<void>;
  onOpenPortal?: () => Promise<void>;
  onSyncPortal?: () => Promise<void>;
  onGenerateSubjective?: (question: QuizQuestion) => Promise<string>;
  extraHeaderActions?: React.ReactNode;
  warningAlert?: React.ReactNode;
}

export function QuizPanel({
  quiz,
  dryRun = false,
  weight,
  onSnapshot,
  active = false,
  onClose: _onClose,
  isExam = false,
  limitTime,
  onMatchQa,
  onPrepareQa,
  onSolveAi,
  onSubmit,
  onSaveDraft,
  onOpenPortal,
  onSyncPortal,
  onGenerateSubjective,
  warningAlert,
}: QuizPanelProps) {
  const cacheKey = getQuizCacheKey(quiz.accountId, quiz.cid, quiz.taskId, quiz.resourceId);
  const sourcesKey = getQuizSourcesKey(cacheKey);
  const [answers, setAnswers] = useState<QuizAnswers>(() => {
    if (quiz.stage !== "passed") {
      const cached = loadQuizCache(cacheKey);
      if (cached && Object.keys(cached).length > 0) {
        return { ...quiz.answers, ...cached };
      }
    } else if (quiz.studentAnswers && Object.keys(quiz.studentAnswers).length > 0) {
      return { ...quiz.answers, ...quiz.studentAnswers };
    }
    return quiz.answers;
  });
  const [answerSources, setAnswerSources] = useState<AnswerSourceMap>(() => {
    if (
      quiz.stage === "passed" &&
      quiz.studentAnswers &&
      Object.keys(quiz.studentAnswers).length > 0
    ) {
      const initial: AnswerSourceMap = { ...loadQuizSources(sourcesKey) };
      for (const qid of Object.keys(quiz.studentAnswers)) {
        initial[qid] = { source: "user" };
      }
      return initial;
    }
    return loadQuizSources(sourcesKey);
  });
  const [busy, setBusy] = useState(false);
  const [manual, setManual] = useState(false);
  const [watchEnabled, setWatchEnabled] = useState(false);
  const [reviews, setReviews] = useState<QuizReview[]>(quiz.reviews ?? []);
  const [confirmSubmitOpen, setConfirmSubmitOpen] = useState(false);
  const isCustomMode = Boolean(onMatchQa || onSolveAi || onSubmit || isExam);

  useEffect(() => {
    setReviews(quiz.reviews ?? []);
  }, [quiz.reviews]);

  // 已通过测验：只读查询题库命中/排除说明用于展示差异，绝不写回 answers 或本地缓存。
  // 试卷/作业模式由 ExamPaperModal 统一查询，这里只覆盖课程测验，避免重复调用。
  useEffect(() => {
    if (quiz.stage !== "passed" || isCustomMode || quiz.questions.length === 0) return;
    let cancelled = false;
    void invoke<[QuizAnswers, QuizReview[], QuizAnswers]>("get_uooc_qa_reviews_for_questions", {
      questions: quiz.questions,
    })
      .then(([, fetchedReviews]) => {
        if (cancelled) return;
        setReviews((prev) => {
          const existing = new Set(prev.map((r) => `${r.questionId}:${r.message}`));
          const additions = (fetchedReviews ?? []).filter(
            (r) => !existing.has(`${r.questionId}:${r.message}`),
          );
          return additions.length > 0 ? [...prev, ...additions] : prev;
        });
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [quiz.stage, quiz.questions, onMatchQa, onSolveAi, onSubmit, isExam]);

  const answerSourcesRef = useRef(answerSources);
  answerSourcesRef.current = answerSources;
  const persistSources = (next: AnswerSourceMap) => {
    answerSourcesRef.current = next;
    setAnswerSources(next);
    saveQuizSources(sourcesKey, next);
  };

  const [showHtmlTags, setShowHtmlTags] = useHtmlTagVisibility();
  const [actionModal, setActionModal] = useState<{
    type: "matchQa" | "generate" | "submit";
    title: string;
    step: number;
    completed: boolean;
    summary?: string;
    progress?: QaPrepareProgress;
  } | null>(null);

  const [liveSessions, setLiveSessions] = useState<AiSessionEntry[]>(quiz.aiSessions ?? []);
  const [portalAction, setPortalAction] = useState<"open" | "sync">("open");

  const [secondsRemaining, setSecondsRemaining] = useState<number>(() => {
    if (typeof limitTime === "number" && limitTime > 0) {
      return limitTime * 60;
    }
    return 0;
  });

  useEffect(() => {
    if (typeof limitTime === "number" && limitTime > 0) {
      setSecondsRemaining(limitTime * 60);
    }
  }, [limitTime]);

  useEffect(() => {
    if (quiz.stage === "passed" || !(typeof limitTime === "number" && limitTime > 0)) {
      return;
    }
    const timer = setInterval(() => {
      setSecondsRemaining((prev) => {
        if (prev <= 1) {
          clearInterval(timer);
          return 0;
        }
        return prev - 1;
      });
    }, 1000);

    return () => {
      clearInterval(timer);
    };
  }, [quiz.stage, limitTime]);

  useEffect(() => {
    setPortalAction("open");
  }, [quiz.cid, quiz.taskId]);

  const isDirtyRef = useRef(false);
  const submittedRef = useRef(false);
  const answersRef = useRef(answers);
  answersRef.current = answers;
  const quizRef = useRef(quiz);
  quizRef.current = quiz;
  const [mcpReviewOpen, setMcpReviewOpen] = useState(false);
  const [mcpPending, setMcpPending] = useState(false);
  const mcpPendingRef = useRef(false);
  const mcpBuffer = useMcpAnswerBuffer({
    cid: quiz.cid,
    taskId: quiz.taskId,
    enabled: isExam && quiz.stage !== "passed",
  });
  const examQuestionsRef = useRef(quiz.questions);
  examQuestionsRef.current = quiz.questions;
  const applyMcpBuffer = async () => {
    if (!mcpBuffer || mcpPendingRef.current) return;
    mcpPendingRef.current = true;
    setMcpPending(true);
    const reviewByQid = new Map(mcpBuffer.reviews.map((r) => [r.questionId, r]));
    const incomingSources: AnswerSourceMap = {};
    for (const qid of Object.keys(mcpBuffer.answers)) {
      const reason = reviewByQid.get(qid)?.message;
      incomingSources[qid] = { source: "ai", ...(reason ? { reason } : {}) };
    }
    const merged = mergeAnswersByPriority(
      answersRef.current,
      answerSourcesRef.current,
      mcpBuffer.answers,
      incomingSources,
      examQuestionsRef.current,
    );
    persistSources(merged.sources);
    setAnswers(merged.answers);
    saveQuizCache(cacheKey, merged.answers);
    isDirtyRef.current = true;
    try {
      await clearMcpAnswerBuffer(quiz.cid, quiz.taskId);
      toast.success("已应用 MCP 建议修改");
    } catch {
      toast.danger("清理 MCP 建议缓冲区失败");
    }
    mcpPendingRef.current = false;
    setMcpPending(false);
    setMcpReviewOpen(false);
  };

  const discardMcpBuffer = async () => {
    if (mcpPendingRef.current) return;
    mcpPendingRef.current = true;
    setMcpPending(true);
    try {
      await clearMcpAnswerBuffer(quiz.cid, quiz.taskId);
      toast.info("已撤销 MCP 建议修改");
    } catch {
      toast.danger("清理 MCP 建议缓冲区失败");
    }
    mcpPendingRef.current = false;
    setMcpPending(false);
    setMcpReviewOpen(false);
  };

  const revisionRef = useRef(quiz.revision);
  useEffect(() => {
    revisionRef.current = quiz.revision;
  }, [quiz.revision]);
  const weightRef = useRef(weight);
  useEffect(() => {
    weightRef.current = weight;
  }, [weight]);
  const onSnapshotRef = useRef(onSnapshot);
  useEffect(() => {
    onSnapshotRef.current = onSnapshot;
  }, [onSnapshot]);
  const busyRef = useRef(busy);
  busyRef.current = busy;

  useEffect(() => {
    if (quiz.aiSessions && quiz.aiSessions.length > 0) {
      setLiveSessions(quiz.aiSessions);
    }
  }, [quiz.aiSessions]);

  useEffect(() => {
    let mounted = true;
    let unlistenFn: (() => void) | undefined;
    try {
      listen<AiSessionEntry>("uooc-ai-session-progress", (event) => {
        if (!mounted) return;
        const entry = event.payload;
        setLiveSessions((prev) => {
          const next = [...prev];
          const idx = next.findIndex((s) => s.batchIndex === entry.batchIndex);
          if (idx >= 0) {
            next[idx] = entry;
          } else {
            next.push(entry);
          }
          return next;
        });
      })
        .then((unlisten) => {
          if (!mounted) {
            unlisten();
          } else {
            unlistenFn = unlisten;
          }
        })
        .catch(() => {});
    } catch {
      // Non-tauri or mock environment safe fallback
    }
    return () => {
      mounted = false;
      unlistenFn?.();
    };
  }, []);

  // 监听 quiz 变化，自动将答案值规范化为对应选项的 option.id；当有题库标准答案或 AI 判定推荐答案时，自动切换选中该答案
  useEffect(() => {
    const isPassed = quiz.stage === "passed";
    const cached = !isPassed ? loadQuizCache(cacheKey) : null;
    const baseAnswers: QuizAnswers =
      isPassed && quiz.studentAnswers && Object.keys(quiz.studentAnswers).length > 0
        ? { ...quiz.answers, ...quiz.studentAnswers }
        : cached && Object.keys(cached).length > 0
          ? { ...quiz.answers, ...cached }
          : { ...quiz.answers };
    const nextAnswers: QuizAnswers = { ...baseAnswers };
    const loadedSources = answerSourcesRef.current;
    const nextSources: AnswerSourceMap = { ...loadedSources };
    if (isPassed && quiz.studentAnswers && Object.keys(quiz.studentAnswers).length > 0) {
      for (const qid of Object.keys(quiz.studentAnswers)) {
        nextSources[qid] = { source: "user" };
      }
    }
    let hasAutoSelected = false;
    let sourcesChanged = false;

    for (const q of quiz.questions) {
      if (isPassed) {
        const curr = nextAnswers[q.id];
        if (curr && curr.length > 0) {
          nextAnswers[q.id] = curr.map((val) => findMatchingOptionId(q.options, val));
        }
        continue;
      }

      // 1. 优先找题库匹配的标准答案 (来自题库 review 或已确认答案)
      const stdReview = quiz.reviews.find(
        (r) =>
          r.questionId === q.id &&
          (r.message.includes("题库") ||
            r.message.includes("标准答案") ||
            r.message.includes("已确认答案")) &&
          !r.message.includes("排除"),
      );
      // 2. 其次找 AI 判定推荐答案 (来自 AI review)
      const aiReview = quiz.reviews.find(
        (r) =>
          r.questionId === q.id &&
          !r.message.includes("题库") &&
          !r.message.includes("已确认答案") &&
          !r.message.includes("排除") &&
          r.answers.length > 0,
      );

      const targetReview = stdReview ?? aiReview;
      if (targetReview && targetReview.answers.length > 0) {
        const source: AnswerSource = {
          ...sourceFromReview(targetReview),
          ...(targetReview === aiReview && targetReview.message.includes("理由")
            ? {
                reason: targetReview.message
                  .split("理由")[1]
                  ?.replace(/^[/：:]\s*/, "")
                  .trim(),
              }
            : {}),
        };
        // 与官网同步共用来源优先级：只有 review 来源不低于本地来源时才允许覆盖答案，
        // 同级按本地优先（本地来源更高时整题保留，包括答案值与来源）。
        const localSource = loadedSources[q.id];
        if (answerSourceRank(source) >= answerSourceRank(localSource)) {
          const mapped = targetReview.answers.map((ans) => findMatchingOptionId(q.options, ans));
          const prev = nextAnswers[q.id];
          if (!prev || prev.length !== mapped.length || prev.some((v, i) => v !== mapped[i])) {
            nextAnswers[q.id] = mapped;
            hasAutoSelected = true;
          }
          if (
            !nextSources[q.id] ||
            answerSourceRank(nextSources[q.id]) < answerSourceRank(source)
          ) {
            nextSources[q.id] = source;
            sourcesChanged = true;
          }
        } else {
          const curr = nextAnswers[q.id];
          if (curr && curr.length > 0) {
            nextAnswers[q.id] = curr.map((val) => findMatchingOptionId(q.options, val));
          }
        }
      } else {
        const curr = nextAnswers[q.id];
        if (curr && curr.length > 0) {
          nextAnswers[q.id] = curr.map((val) => findMatchingOptionId(q.options, val));
        }
      }
    }
    setAnswers(nextAnswers);
    if (
      sourcesChanged ||
      (isPassed && quiz.studentAnswers && Object.keys(quiz.studentAnswers).length > 0)
    ) {
      persistSources(nextSources);
    }

    if (!isPassed) {
      if (hasAutoSelected) {
        saveQuizCache(cacheKey, nextAnswers);
        isDirtyRef.current = true;
      } else if (cached && hasAnswersDifferences(cached, nextAnswers)) {
        isDirtyRef.current = true;
      }
    }
  }, [quiz.revision, quiz.answers, quiz.reviews, quiz.questions, cacheKey, quiz.stage]);

  // 当 modal 关闭时（组件卸载），若答案有更新且未提交，自动执行服务端保存
  useEffect(() => {
    return () => {
      if (submittedRef.current) return;
      if (busyRef.current) return;
      const currentQuiz = quizRef.current;
      if (!currentQuiz) return;
      if (currentQuiz.stage === "passed") return;
      if (currentQuiz.questions.length === 0) return;
      if (!isDirtyRef.current) return;

      const currentAnswers = answersRef.current;
      const sanitized = sanitizeAnswersForDraft(currentQuiz.questions, currentAnswers);

      if (onSaveDraft) {
        void onSaveDraft(sanitized)
          .then(() => {
            toast.success("草稿已自动保存");
          })
          .catch(() => {});
        return;
      }

      if (!(typeof weightRef.current === "number" && weightRef.current > 0)) return;

      void invoke<UoocSnapshot>("save_uooc_quiz_answers", {
        cid: currentQuiz.cid,
        revision: revisionRef.current,
        answers: sanitized,
      })
        .then((state) => {
          if (state) {
            onSnapshotRef.current?.(state);
            toast.success("测验草稿已自动保存");
          }
        })
        .catch(() => {});
    };
  }, [onSaveDraft]);

  const running =
    active && ["preparing", "generating", "submitting", "verifying"].includes(quiz.stage);
  const isWeightDisabled = !isCustomMode && !(typeof weight === "number" && weight > 0);
  const disabled = busy || running || isWeightDisabled;

  const run = async (fn: () => Promise<void>) => {
    setBusy(true);
    try {
      await fn();
    } catch (e) {
      const msg =
        typeof e === "string" ? e : (e as { message?: string })?.message || "操作失败，请重试";
      toast.danger("操作失败", { description: msg });
      setActionModal(null);
    } finally {
      setBusy(false);
    }
  };

  const control = async (action: "generate" | "check" | "matchQa") => {
    const nextSnapshot = await invoke<UoocSnapshot>("control_uooc_quiz", {
      cid: quiz.cid,
      revision: revisionRef.current,
      action,
    });
    if (onSnapshot) onSnapshot(nextSnapshot);
    const nextQuiz = Object.values(nextSnapshot.quizzes ?? {}).find(
      (q) => q.accountId === quiz.accountId && q.cid === quiz.cid,
    );
    if (nextQuiz) {
      revisionRef.current = nextQuiz.revision;

      // 官网同步不得直接覆盖本地答案：按来源优先级逐题合并。
      // 本地为空直接接受官网数据，冲突时只有更高优先级的来源才能胜出。
      const localAnswers: QuizAnswers = answersRef.current ?? loadQuizCache(cacheKey) ?? {};
      const localSources: AnswerSourceMap = answerSourcesRef.current ?? loadQuizSources(sourcesKey);
      const incomingSources: AnswerSourceMap = {};
      for (const q of nextQuiz.questions) {
        const stdRev = nextQuiz.reviews.find(
          (r) =>
            r.questionId === q.id &&
            (r.message.includes("题库") ||
              r.message.includes("标准答案") ||
              r.message.includes("已确认答案")) &&
            !r.message.includes("排除"),
        );
        const aiRev = nextQuiz.reviews.find(
          (r) =>
            r.questionId === q.id &&
            !r.message.includes("题库") &&
            !r.message.includes("已确认答案") &&
            !r.message.includes("排除") &&
            r.answers.length > 0,
        );
        const targetRev = stdRev ?? aiRev;
        if (targetRev && targetRev.answers.length > 0) {
          incomingSources[q.id] = sourceFromReview(targetRev);
        }
      }
      const merged = mergeAnswersByPriority(
        localAnswers,
        localSources,
        nextQuiz.answers,
        incomingSources,
        nextQuiz.questions,
      );

      setAnswers(merged.answers);
      persistSources(merged.sources);
      if (quiz.stage !== "passed") {
        saveQuizCache(cacheKey, merged.answers);
        isDirtyRef.current = true;
      }
      if (nextQuiz.aiSessions && nextQuiz.aiSessions.length > 0) {
        setLiveSessions(nextQuiz.aiSessions);
      }
    }
    return nextSnapshot;
  };

  const save = async () => {
    const sanitized = sanitizeAnswersForDraft(quiz.questions, answers);
    if (onSaveDraft) {
      await onSaveDraft(sanitized);
      isDirtyRef.current = false;
      saveQuizCache(cacheKey, answers);
      return { ...quiz, answers: sanitized };
    }
    const state = await invoke<UoocSnapshot>("save_uooc_quiz_answers", {
      cid: quiz.cid,
      revision: revisionRef.current,
      answers: sanitized,
    });
    isDirtyRef.current = false;
    saveQuizCache(cacheKey, answers);
    if (state) {
      if (onSnapshot) onSnapshot(state);
      const updated = Object.values(state?.quizzes ?? {}).find(
        (q) => q.accountId === quiz.accountId && q.cid === quiz.cid,
      );
      if (updated) {
        revisionRef.current = updated.revision;
      }
      return updated;
    }
    return undefined;
  };

  const set = (id: string, values: string[], source?: AnswerSource) => {
    setAnswers((old) => {
      const next = { ...old, [id]: values };
      saveQuizCache(cacheKey, next);
      isDirtyRef.current = true;
      return next;
    });
    persistSources({ ...answerSourcesRef.current, [id]: source ?? { source: "user" } });
  };

  const handleActionWithModal = async (
    action: "matchQa" | "generate" | "submit",
    title: string,
  ) => {
    if (action === "generate") {
      setLiveSessions([]);
    }
    setActionModal({ type: action, title, step: 2, completed: false, progress: undefined });
    const setProgress = (p: QaPrepareProgress) =>
      setActionModal((prev) => (prev ? { ...prev, progress: p } : null));
    await run(async () => {
      type BankResult = {
        answers: QuizAnswers;
        reviews: QuizReview[];
        wrongOptions: QuizAnswers;
        matched?: number;
        prepared?: QaPrepareResult;
      };
      let bankResult: BankResult | undefined;
      const usesPrepare = Boolean(onPrepareQa && (action === "matchQa" || action === "generate"));

      // 预匹配：有 onPrepareQa 时优先落库 + 本地匹配；返回对象表示匹配已完成，
      // 返回 void 表示只落库（课程测验仍走后端 control）。
      if (onPrepareQa && (action === "matchQa" || action === "generate")) {
        const prepared = await onPrepareQa(quiz.questions, setProgress);
        if (prepared && "answers" in prepared) {
          bankResult = {
            answers: prepared.answers,
            reviews: prepared.reviews,
            wrongOptions: prepared.wrongOptions,
            matched: prepared.stats.matched,
            prepared,
          };
        }
      } else if (action === "matchQa" && onMatchQa) {
        const result = await onMatchQa(quiz.questions);
        bankResult = { answers: result.answers, reviews: result.reviews, wrongOptions: {} };
      }

      if (bankResult) {
        const wrongReviews: QuizReview[] = Object.entries(bankResult.wrongOptions).map(
          ([questionId, ans]) => ({
            questionId,
            answers: ans,
            probabilities: {},
            message: "本地题库标记排除选项",
          }),
        );
        const nextAnswers = { ...answers, ...bankResult.answers };
        const nextSources: AnswerSourceMap = { ...answerSourcesRef.current };
        // 用户手选/解锁（不论是否作答）以及已有 AI 答案的题，题库匹配不得覆盖其来源。
        const userDecidedQids = new Set(
          Object.entries(nextSources)
            .filter(
              ([qid, s]) =>
                s.source === "user" ||
                s.source === "user-unlocked" ||
                (s.source === "ai" && (nextAnswers[qid]?.length ?? 0) > 0),
            )
            .map(([qid]) => qid),
        );
        for (const q of quiz.questions) {
          const matchedRev = bankResult.reviews.find(
            (r) => r.questionId === q.id && r.answers.length > 0 && !r.message.includes("排除"),
          );
          const matchInfo = bankResult.prepared?.matches?.[q.id];
          const userUnlocked = userDecidedQids.has(q.id);
          if (matchedRev) {
            nextAnswers[q.id] = matchedRev.answers.map((ans) =>
              findMatchingOptionId(q.options, ans),
            );
            if (userUnlocked) {
              // 用户手选/解锁或已有 AI 答案的题保留原有来源，题库匹配不得覆盖其优先级。
              // 答案值仍由题库刷新，避免 AI 旧答案残留；来源与锁定状态保持最高优先级。
              // 注意：这里有意保留 source:'ai'（而非改回 'qa'），以维持 AI 答案的展示优先级。
            } else {
              nextSources[q.id] = {
                ...sourceFromReview(matchedRev),
                ...(matchInfo
                  ? {
                      locked: matchInfo.locked,
                      ...(matchInfo.exact ? { exact: true } : {}),
                      ...(matchInfo.confidence !== undefined
                        ? { confidence: matchInfo.confidence }
                        : {}),
                    }
                  : {}),
              };
              if (matchInfo && !matchInfo.locked) {
                nextSources[q.id].locked = false;
              }
            }
          } else if (bankResult.answers[q.id]) {
            if (!userUnlocked) {
              nextSources[q.id] = {
                source: "qa",
                ...(matchInfo
                  ? {
                      ...(matchInfo.exact ? { exact: true } : {}),
                      confidence: matchInfo.confidence,
                    }
                  : {}),
              };
            }
          } else if (matchInfo && !userUnlocked) {
            // 模糊匹配即使没有给出确定答案，也记录置信度供 AI 与展示使用。
            nextSources[q.id] = {
              source: "qa",
              confidence: matchInfo.confidence,
              locked: false,
            };
          }
        }
        setAnswers(nextAnswers);
        persistSources(nextSources);
        saveQuizCache(cacheKey, nextAnswers);
        isDirtyRef.current = true;

        const incomingReviews = [...bankResult.reviews, ...wrongReviews];
        const mergedReviews = [
          ...reviews.filter((r) => !incomingReviews.some((nr) => nr.questionId === r.questionId)),
          ...incomingReviews,
        ];
        setReviews(mergedReviews);

        if (action === "matchQa") {
          setActionModal((prev) =>
            prev
              ? {
                  ...prev,
                  step: 3,
                  completed: true,
                  summary: `题库匹配完成，本地题库命中 ${bankResult?.matched ?? Object.keys(bankResult?.answers ?? {}).length} 题答案`,
                }
              : null,
          );
          return;
        }
      }

      if (action === "generate" && onSolveAi && !(usesPrepare && !bankResult)) {
        const effectiveReviews = bankResult
          ? [
              ...reviews.filter(
                (r) =>
                  !bankResult?.reviews.some((nr) => nr.questionId === r.questionId) &&
                  !Object.keys(bankResult?.wrongOptions ?? {}).includes(r.questionId),
              ),
              ...bankResult.reviews,
              ...Object.entries(bankResult.wrongOptions).map(([questionId, ans]) => ({
                questionId,
                answers: ans,
                probabilities: {},
                message: "本地题库标记排除选项",
              })),
            ]
          : reviews;
        const currentSources = answerSourcesRef.current;
        const storedSources = loadQuizSources(sourcesKey);
        const effectiveSources: AnswerSourceMap = { ...currentSources, ...storedSources };
        const confirmedQids = new Set<string>();
        // 优先级：用户解锁 > 题库准确锁定 > 用户手选 > AI 判题 > 题库模糊。
        // 逐题核对结构化来源来决定是否跳过 AI；用户解锁但未作答的题即使题库给出
        // review，也要重新进入 AI 判题，保证解锁字段是最高优先级。
        let skippedByQa = 0;
        let skippedByUserOrAi = 0;
        for (const q of quiz.questions) {
          const src = effectiveSources[q.id];
          // 兜底只认题库确认的 review；上一次 AI 判题的 review 不能伪装成题库命中。
          const hasQaConfirmedReview = effectiveReviews.some(
            (r) =>
              r.questionId === q.id &&
              r.answers.length > 0 &&
              !r.message.includes("排除") &&
              sourceFromReview(r).source === "qa",
          );
          if (src?.source === "user-unlocked") {
            if ((answers[q.id]?.length ?? 0) > 0) {
              confirmedQids.add(q.id);
              skippedByUserOrAi += 1;
            }
            continue;
          }
          if (src?.source === "user") {
            confirmedQids.add(q.id);
            skippedByUserOrAi += 1;
            continue;
          }
          if (src?.source === "ai" && (answers[q.id]?.length ?? 0) > 0) {
            confirmedQids.add(q.id);
            skippedByUserOrAi += 1;
            continue;
          }
          if (src?.source === "qa" && src.locked === true) {
            confirmedQids.add(q.id);
            skippedByQa += 1;
            continue;
          }
          if (hasQaConfirmedReview) {
            confirmedQids.add(q.id);
            skippedByQa += 1;
          }
        }
        const wrongOptions: QuizAnswers = {};
        for (const review of effectiveReviews) {
          if (review.answers.length > 0 && review.message.includes("排除")) {
            wrongOptions[review.questionId] = review.answers;
          }
        }
        const questionsForAi = quiz.questions.filter((q) => !confirmedQids.has(q.id));
        if (questionsForAi.length === 0) {
          const skipSummary =
            skippedByQa > 0 && skippedByUserOrAi === 0
              ? "全部题目已在题库中命中确认答案，无需向 AI 发起请求（已节省 Token 消耗）"
              : skippedByUserOrAi > 0 && skippedByQa === 0
                ? "全部题目已由用户或 AI 完成作答，无需再次调用 AI；如需重做请解锁对应题目"
                : `全部题目已完成作答（题库确认 ${skippedByQa} 题、用户/AI ${skippedByUserOrAi} 题），无需再次调用 AI`;
          setActionModal((prev) =>
            prev ? { ...prev, step: 3, completed: true, summary: skipSummary } : null,
          );
          return;
        }

        const qaEvidence: QaMatchEvidence[] = [];
        const aiQuestionIds = new Set(questionsForAi.map((q) => q.id));
        for (const qid of aiQuestionIds) {
          const info = bankResult?.prepared?.matches?.[qid];
          if (
            info &&
            !info.locked &&
            ((info.supportingAnswers?.length ?? 0) > 0 || Boolean(info.referenceStem))
          ) {
            qaEvidence.push({
              qid,
              supportingAnswers: info.supportingAnswers ?? [],
              referenceStem: info.referenceStem ?? "",
              confidence: info.confidence,
            });
          }
        }

        setProgress({ stage: "ai", current: 0, total: 0, message: "正在调用 AI 答题…" });
        // 先算好完整答案（题库 + AI + 用户保留项），再交给调用方全量写回服务端。
        const nextAnswers = { ...(bankResult ? { ...answers, ...bankResult.answers } : answers) };
        for (const [qid, ans] of Object.entries(bankResult?.answers ?? {})) {
          const q = quiz.questions.find((item) => item.id === qid);
          if (q) nextAnswers[qid] = ans.map((v) => findMatchingOptionId(q.options, v));
        }
        const result = await onSolveAi(
          questionsForAi,
          (entry) => {
            setLiveSessions((prev) => {
              const next = [...prev];
              const idx = next.findIndex((s) => s.batchIndex === entry.batchIndex);
              if (idx >= 0) {
                next[idx] = entry;
              } else {
                next.push(entry);
              }
              return next;
            });
          },
          wrongOptions,
          qaEvidence,
          nextAnswers,
        );
        const nextSources: AnswerSourceMap = { ...answerSourcesRef.current };
        for (const [qid, ans] of Object.entries(result.answers)) {
          if (!confirmedQids.has(qid)) {
            const q = quiz.questions.find((item) => item.id === qid);
            if (q) {
              nextAnswers[qid] = ans.map((v) => findMatchingOptionId(q.options, v));
            } else {
              nextAnswers[qid] = ans;
            }
            const review = result.reviews.find((r) => r.questionId === qid);
            nextSources[qid] = {
              source: "ai",
              ...(review?.message
                ? { reason: review.message.split("理由/解析：")[1]?.trim() || review.message }
                : {}),
            };
          }
        }
        setAnswers(nextAnswers);
        persistSources(nextSources);
        saveQuizCache(cacheKey, nextAnswers);
        isDirtyRef.current = true;

        const mergedReviews = [
          ...effectiveReviews.filter((r) => confirmedQids.has(r.questionId)),
          ...result.reviews.filter((r) => !confirmedQids.has(r.questionId)),
        ];
        setReviews(mergedReviews);
        setActionModal((prev) =>
          prev
            ? {
                ...prev,
                step: 3,
                completed: true,
                summary: `AI 智能答题完成，已为 ${Object.keys(result.answers).length} 题生成推荐作答`,
              }
            : null,
        );
        return;
      }

      if (action === "submit" && onSubmit) {
        submittedRef.current = true;
        try {
          const sanitized = sanitizeAnswersForDraft(quiz.questions, answers);
          await onSubmit(sanitized);
          clearQuizCache(cacheKey);
          clearQuizSources(sourcesKey);
          setAnswerSources({});
          setActionModal((prev) =>
            prev ? { ...prev, step: 3, completed: true, summary: "试卷已成功提交" } : null,
          );
          return;
        } catch (e) {
          submittedRef.current = false;
          throw e;
        }
      }

      // Default course quiz handling:
      let nextSnapshot: UoocSnapshot | undefined;
      if (action === "submit") {
        submittedRef.current = true;
        try {
          const saved = await save();
          if (!saved) throw new Error("草稿已失效");
          nextSnapshot = await invoke<UoocSnapshot>("control_uooc_quiz", {
            cid: quiz.cid,
            revision: saved.revision,
            action: "submit",
          });
          if (onSnapshot) onSnapshot(nextSnapshot);
          clearQuizCache(cacheKey);
          clearQuizSources(sourcesKey);
          setAnswerSources({});
        } catch (e) {
          submittedRef.current = false;
          throw e;
        }
      } else {
        if (usesPrepare && !bankResult) {
          setProgress({
            stage: "ai",
            current: 0,
            total: 0,
            message: action === "generate" ? "正在调用 AI 答题…" : "正在从本地题库匹配…",
          });
        }
        nextSnapshot = await control(action);
      }
      const updatedQuiz = nextSnapshot
        ? Object.values(nextSnapshot.quizzes ?? {}).find(
            (q) => q.accountId === quiz.accountId && q.cid === quiz.cid,
          )
        : undefined;
      const summaryMsg = updatedQuiz?.message;
      setActionModal((prev) =>
        prev ? { ...prev, step: 3, completed: true, summary: summaryMsg } : null,
      );
    });
  };

  const handleOpenPortal = async () => {
    // 已通过的测验打开官网只是查看答卷：不启用提交轮询，避免立即触发多余同步。
    if (quiz.stage !== "passed") setWatchEnabled(true);
    await run(async () => {
      if (onOpenPortal) {
        await onOpenPortal();
      } else {
        await invoke("open_uooc_quiz_portal", { cid: quiz.cid });
      }
      setPortalAction("sync");
    });
  };

  const handleSyncPortal = async () => {
    await run(async () => {
      if (onSyncPortal) {
        await onSyncPortal();
      } else {
        await control("check");
      }
      toast.success("已同步官网试卷数据");
    });
  };

  usePaperSubmissionWatcher({
    cid: quiz.cid,
    taskId: quiz.taskId,
    enabled: watchEnabled,
    onSubmitted: () => {
      setWatchEnabled(false);
      void handleSyncPortal();
      if (!isCustomMode && quiz.taskId) {
        void invoke<UoocSnapshot>("fetch_uooc_completed_quiz", {
          cid: quiz.cid,
          taskId: quiz.taskId,
        })
          .then((next) => {
            if (next) onSnapshotRef.current?.(next);
          })
          .catch(() => {});
      }
    },
  });

  // 官网测验页上的作答改动实时回填到软件侧（仅未通过的测验）。
  usePortalAnswerSync({
    cid: quiz.cid,
    taskId: quiz.taskId,
    enabled: watchEnabled && quiz.stage !== "passed",
    onAnswers: (answers) => {
      if (quiz.stage === "passed") return;
      // 只同步真正变化的题，避免仅打开官网就解锁全部题目。
      const current = answersRef.current;
      const merged = { ...current };
      const changed: string[] = [];
      for (const [qid, value] of Object.entries(answers)) {
        const prev = current[qid] ?? [];
        const prevSorted = [...prev].map((v) => String(v).trim()).sort();
        const nextSorted = [...value].map((v) => String(v).trim()).sort();
        if (
          prevSorted.length !== nextSorted.length ||
          prevSorted.some((v, i) => v !== nextSorted[i])
        ) {
          merged[qid] = value;
          changed.push(qid);
        }
      }
      if (changed.length === 0) return;
      setAnswers(merged);
      saveQuizCache(cacheKey, merged);
      const nextSources = { ...answerSourcesRef.current };
      for (const qid of changed) {
        nextSources[qid] = { source: "user-unlocked", locked: false };
      }
      persistSources(nextSources);
      isDirtyRef.current = true;
    },
  });

  const handleUploadDraft = async () => {
    await run(async () => {
      const sanitized = sanitizeAnswersForDraft(quiz.questions, answers);
      if (onSaveDraft) {
        await onSaveDraft(sanitized);
        isDirtyRef.current = false;
        saveQuizCache(cacheKey, answers);
        toast.success("草稿已成功保存至官网");
        return;
      }
      await save();
      if (!dryRun && quiz.taskId) {
        await invoke("save_uooc_exam_draft", {
          cid: quiz.cid,
          taskId: quiz.taskId,
          answers: sanitized,
          questions: quiz.questions,
        });
        toast.success("草稿已成功上传并保存至官网");
      } else if (dryRun) {
        toast.info("预览模式：草稿已在本地保存，未上传至官网");
      } else {
        toast.success("草稿已保存");
      }
    });
  };

  const handleSubjectiveAi = async (q: QuizQuestion) => {
    await run(async () => {
      let generated = "";
      if (onGenerateSubjective) {
        generated = await onGenerateSubjective(q);
      } else {
        generated = await invoke<string>("generate_uooc_subjective", {
          stem: q.text,
          question: q,
          context: null,
          referenceExamples: null,
        });
      }
      set(q.id, [generated], { source: "ai", reason: generated });
      toast.success("AI 已生成作答草稿");
    });
  };

  // 判定并格式化题目类型标签（参考本地题库浏览模块）
  const resolveQuestionTypeLabel = (q: QuizQuestion): string => {
    if (q.kind === "subjective") return "简答/论述题";
    if (q.kind === "text") return "填空题";
    if (q.kind === "multiple") return "多选题";
    if (q.options.length === 2) {
      const t0 = q.options[0].text.trim().toLowerCase();
      const t1 = q.options[1].text.trim().toLowerCase();
      if (
        (t0.includes("正确") || t0.includes("对") || t0 === "true" || t0 === "t" || t0 === "a") &&
        (t1.includes("错误") || t1.includes("错") || t1 === "false" || t1 === "f" || t1 === "b")
      ) {
        return "判断题";
      }
    }
    return "单选题";
  };

  // 计算每个选项的标注状态（标准答案 / 排除答案 / AI判定 / 用户已选），独立于可变的用户临时编辑状态
  const getOptionBadges = (
    q: QuizQuestion,
    optId: string,
    optText: string,
    currentSelected: string[],
  ) => {
    const optObj = { id: optId, text: optText };

    // 1. 题库匹配的标准答案：只认官网 correctAnswers 或题库 review；
    //    已通过时绝不能把用户作答 quiz.answers 当作标准答案。
    const isPassed = quiz.stage === "passed";
    const standardValues = quiz.correctAnswers?.[q.id] ?? [];
    const passedMatch = standardValues.some((ans) => isOptionMatch(optObj, ans));

    const bankReview = reviews.find(
      (r) =>
        r.questionId === q.id &&
        (r.message.includes("题库") ||
          r.message.includes("已确认答案") ||
          r.message.includes("标准答案") ||
          r.message.includes("精确命中") ||
          r.message.includes("向量命中")) &&
        !r.message.includes("排除"),
    );
    const bankMatch = bankReview
      ? bankReview.answers.some((ans) => isOptionMatch(optObj, ans))
      : false;

    const isStandard = passedMatch || bankMatch;

    // 2. 题库排除答案 (来自题库排除 review)
    const excludeReview = reviews.find(
      (r) =>
        r.questionId === q.id && (r.message.includes("排除") || r.message.includes("请勿选择")),
    );
    const cleanOptText = stripHtml(optText);
    const officialWrong = quiz.wrongAnswers?.[q.id] ?? [];
    // 已提交且本题被判错：官网往往只公布正确答案、不单列错误选项，此时把用户
    // 实际所选且非标准的选项直接标成「排除答案」，让对错落在具体选项上。
    const outcome = quiz.questionResults?.[q.id];
    const wrongPick =
      isPassed &&
      outcome?.correct === false &&
      currentSelected.some((ans) => isOptionMatch(optObj, ans));
    const isExcluded =
      !isStandard &&
      (wrongPick ||
        officialWrong.some((ans) => isOptionMatch(optObj, ans)) ||
        (excludeReview
          ? excludeReview.answers.some((ans) => isOptionMatch(optObj, ans)) ||
            excludeReview.message.includes(optId.toUpperCase()) ||
            (cleanOptText.length >= 2 && excludeReview.message.includes(cleanOptText))
          : false));

    // 3. AI 判定答案 (来自 AI review 推荐选项，非题库标准答案)
    const aiReview = reviews.find(
      (r) =>
        r.questionId === q.id &&
        !r.message.includes("题库") &&
        !r.message.includes("已确认答案") &&
        !r.message.includes("排除") &&
        r.answers.length > 0,
    );
    const isAiJudged =
      !isStandard &&
      !isExcluded &&
      (aiReview ? aiReview.answers.some((ans) => isOptionMatch(optObj, ans)) : false);

    // 4. 用户当前是否在界面上选择/勾选了该项（支持自动选择标准答案与 AI 判定答案）
    const isSelected =
      currentSelected.some((ans) => isOptionMatch(optObj, ans)) ||
      (!isPassed && currentSelected.length === 0 && (isStandard || isAiJudged));

    return {
      isStandard,
      isExcluded,
      isAiJudged,
      isSelected,
    };
  };

  // 确定单选题 / 判断题选中的 Radio value
  const getSelectedRadioValue = (q: QuizQuestion): string => {
    const current = answers[q.id]?.[0];
    if (current) {
      const matched = q.options.find((o) => isOptionMatch(o, current));
      if (matched) return matched.id;
      return current;
    }
    // 自动回退选中标准答案项或 AI 判定项
    for (const o of q.options) {
      const b = getOptionBadges(q, o.id, o.text, []);
      if (b.isStandard || b.isAiJudged) return o.id;
    }
    return "";
  };

  // 确定多选题选中的 Checkbox values 列表
  const getSelectedCheckboxValues = (q: QuizQuestion): string[] => {
    const current = answers[q.id];
    if (current && current.length > 0) {
      return current.map((val) => {
        const matched = q.options.find((o) => isOptionMatch(o, val));
        return matched ? matched.id : val;
      });
    }
    // 自动回退选中所有标准答案项或 AI 判定项
    const autoOpts = q.options
      .filter((o) => {
        const b = getOptionBadges(q, o.id, o.text, []);
        return b.isStandard || b.isAiJudged;
      })
      .map((o) => o.id);
    return autoOpts;
  };

  const isModalFinished = Boolean(actionModal?.completed && !busy);
  const unansweredCount = quiz.questions.filter((q) => {
    const val = answers[q.id];
    return !val || val.every((v) => !v.trim());
  }).length;

  return (
    <>
      {/* 4. 上面的 课程测验 <label>测验已完成</> <button>查看测验</> 等作为 Header */}
      <div className="shrink-0 border-b border-separator/40 p-4 sm:p-5">
        <div className="flex flex-wrap items-center justify-between gap-3 pr-8">
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-base font-semibold">{quiz.title || "课程测验"}</span>
            {quiz.stage === "passed" && <Chip color="success">已完成</Chip>}
            {running && <LoadingIndicator size={16} aria-label="处理中" />}
          </div>
          <div className="flex flex-wrap items-center gap-3">
            {typeof limitTime === "number" && limitTime > 0 && quiz.stage !== "passed" && (
              <Chip
                color={secondsRemaining < 300 ? "danger" : "warning"}
                variant="soft"
                size="sm"
                className="font-mono text-xs font-semibold"
              >
                <LuClock className="mr-1 inline-block" />
                剩余时间: {Math.floor(secondsRemaining / 60)}:
                {(secondsRemaining % 60).toString().padStart(2, "0")}
              </Chip>
            )}
            <Switch
              checked={showHtmlTags}
              onChange={(e: any) => setShowHtmlTags(e.detail?.checked ?? e.target?.checked)}
              aria-label="显示 HTML 标签"
            >
              <span className="text-xs">HTML 标签</span>
            </Switch>
            {(quiz.stage === "passed" || quiz.message.includes("当前测验已由服务端确认完成")) &&
              !isCustomMode && (
                <Button
                  variant="tonal"
                  size="xs"
                  disabled={busy || running}
                  onClick={() =>
                    void run(async () => {
                      const next = await invoke<UoocSnapshot>("fetch_uooc_completed_quiz", {
                        cid: quiz.cid,
                        taskId: quiz.taskId || undefined,
                        resourceId: quiz.resourceId || undefined,
                      });
                      if (onSnapshot) onSnapshot(next);
                      toast.success("已成功拉取当前测验已完成的题目与答案");
                    })
                  }
                >
                  查看测验
                </Button>
              )}
          </div>
        </div>
        <p role="status" className="text-xs text-muted mt-1.5">
          {quiz.message || "试卷加载完成"}
        </p>
      </div>

      {/* 1. 题目与选项展示模块：仅 Body 随题目滚动；标注器显示在选项旁边，下方不再堆砌答案框 */}
      <div className="flex-1 overflow-y-auto p-4 sm:p-6 min-h-0 space-y-4">
        {warningAlert && <div className="mb-2">{warningAlert}</div>}
        {quiz.questions.length === 0 && (
          <div className="flex flex-col items-center justify-center p-8 space-y-3 text-center">
            <p className="text-sm text-muted">{quiz.message || "当前测验已完成"}</p>
            <div className="flex items-center gap-2">
              {!isCustomMode && (
                <Button
                  variant="tonal"
                  size="xs"
                  disabled={busy || running}
                  onClick={() =>
                    void run(async () => {
                      const next = await invoke<UoocSnapshot>("fetch_uooc_completed_quiz", {
                        cid: quiz.cid,
                        taskId: quiz.taskId || undefined,
                        resourceId: quiz.resourceId || undefined,
                      });
                      if (onSnapshot) onSnapshot(next);
                      toast.success("已成功拉取当前测验已完成的题目与答案");
                    })
                  }
                >
                  查看测验详情
                </Button>
              )}
              <Button
                variant="text"
                size="xs"
                disabled={busy || running}
                onClick={() => void handleOpenPortal()}
              >
                在官网打开试卷
              </Button>
            </div>
          </div>
        )}
        {(quiz.stage !== "awaitingChoice" || manual) &&
          quiz.questions.map((q, i) => {
            const typeLabel = resolveQuestionTypeLabel(q);

            // 针对填空题查找标准答案与AI判定
            const passedAnswers = quiz.correctAnswers?.[q.id] ?? [];
            const bankReview = reviews.find(
              (r) =>
                r.questionId === q.id &&
                (r.message.includes("题库") ||
                  r.message.includes("已确认答案") ||
                  r.message.includes("标准答案") ||
                  r.message.includes("精确命中") ||
                  r.message.includes("向量命中")),
            );
            const aiReview = reviews.find(
              (r) =>
                r.questionId === q.id &&
                !r.message.includes("题库") &&
                !r.message.includes("已确认答案") &&
                r.answers.length > 0,
            );

            const stemImageCount = countRichImages(q.text);
            const optionImageOffsets = new Map<string, number>();
            let nextImageOffset = stemImageCount;
            for (const option of q.options) {
              optionImageOffsets.set(option.id, nextImageOffset);
              nextImageOffset += countRichImages(option.text);
            }
            const consumedImages = nextImageOffset;
            const questionLocked = isQuestionLocked(q.id, answerSources);

            return (
              <div
                key={q.id}
                className="grid min-w-0 grid-cols-[minmax(0,1fr)] gap-3 rounded-xl border border-separator/50 bg-surface/50 p-4 transition-colors hover:border-separator"
              >
                {/* 题号与题目类型 Chip */}
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <span className="font-semibold text-sm text-foreground">第 {i + 1} 题</span>
                    <Chip size="sm" color="accent">
                      {typeLabel}
                    </Chip>
                    {(() => {
                      // 已提交试卷：展示官网逐题判分（对/错、部分得分）
                      const outcome = quiz.questionResults?.[q.id];
                      if (!outcome) return null;
                      const partial =
                        !outcome.correct &&
                        outcome.earned !== undefined &&
                        outcome.earned > 0 &&
                        outcome.total !== undefined &&
                        outcome.earned < outcome.total - 1e-4;
                      const color = outcome.correct ? "success" : partial ? "warning" : "danger";
                      const label = outcome.correct
                        ? "正确"
                        : partial && outcome.earned !== undefined && outcome.total !== undefined
                          ? `部分得分 ${outcome.earned}/${outcome.total}`
                          : "错误";
                      return (
                        <Chip size="sm" variant="soft" color={color}>
                          {label}
                        </Chip>
                      );
                    })()}
                    {answers[q.id]?.length > 0 &&
                      answerSources[q.id] &&
                      (() => {
                        const s = answerSources[q.id];
                        if (s.source === "user") {
                          return (
                            <Chip size="sm" variant="soft" color="accent">
                              用户作答
                            </Chip>
                          );
                        }
                        if (s.source === "qa") {
                          return (
                            <Chip size="sm" variant="soft" color="success">
                              {s.exact
                                ? "题库精确命中"
                                : s.confidence !== undefined
                                  ? `题库匹配 ${Math.round(s.confidence * 100)}%`
                                  : "题库匹配"}
                            </Chip>
                          );
                        }
                        return (
                          <Chip size="sm" variant="soft" color="accent">
                            AI 答题
                          </Chip>
                        );
                      })()}
                    {questionLocked && quiz.stage !== "passed" && (
                      <Button
                        variant="text"
                        size="xs"
                        onClick={() => {
                          persistSources({
                            ...answerSourcesRef.current,
                            [q.id]: { source: "user-unlocked", locked: false },
                          });
                          toast.success("已解锁该题，可手动修改或重新加入 AI 判题");
                        }}
                      >
                        解锁
                      </Button>
                    )}
                  </div>
                  <span className="font-mono text-xs text-muted">ID: {q.id}</span>
                </div>

                {/* 题干文本（富文本：Markdown 图片 + 旧 HTML 淡化显示）；anywhere 折行长 token 防 min-content 撑爆 */}
                <p className="font-medium [overflow-wrap:anywhere] whitespace-pre-wrap text-foreground">
                  <RichText text={q.text} dataImages={q.images} imageOffset={0} />
                </p>

                {/* 兼容旧数据：文本里没有 Markdown 引用时仍展示剩余图片 */}
                {consumedImages < q.images.length &&
                  q.images
                    .slice(consumedImages)
                    .map((src, index) => (
                      <img
                        key={index}
                        src={src}
                        alt={`第 ${i + 1} 题图片 ${consumedImages + index + 1}`}
                        className="max-h-96 max-w-full rounded-lg border border-separator/40 object-contain"
                      />
                    ))}

                {/* 2 & 3 & 4. 选项列表交互：标注器直接显示在选项旁边 */}
                {q.kind === "single" ? (
                  // material 的 m-radios 没有 <slot>，嵌套在 m-radio 里的「标准答案/排除答案」
                  // 在真实浏览器里不可见，因此单选改用原生 radio 行，与多选题结构一致。
                  <div
                    role="radiogroup"
                    aria-label={`第 ${i + 1} 题答案`}
                    className="grid grid-cols-[minmax(0,1fr)] gap-2"
                  >
                    {q.options.map((o) => {
                      const badges = getOptionBadges(q, o.id, o.text, answers[q.id] ?? []);
                      const isRadioChecked = getSelectedRadioValue(q) === o.id;
                      const optionDisabled = disabled || quiz.stage === "passed" || questionLocked;
                      const borderStyle = badges.isStandard
                        ? "border-success/50 bg-success/10"
                        : badges.isExcluded
                          ? "border-danger/40 bg-danger/5 opacity-85"
                          : badges.isAiJudged
                            ? "border-accent/50 bg-accent/10"
                            : isRadioChecked
                              ? "border-primary/50 bg-primary/10"
                              : "border-separator/40 bg-surface/30 hover:border-separator";

                      return (
                        <label
                          key={o.id}
                          className={`flex items-start gap-2.5 rounded-lg border p-2.5 transition-colors ${optionDisabled ? "cursor-not-allowed" : "cursor-pointer"} ${borderStyle}`}
                        >
                          <input
                            type="radio"
                            name={`quiz-${quiz.cid}-${quiz.taskId}-${q.id}`}
                            value={o.id}
                            checked={isRadioChecked}
                            disabled={optionDisabled}
                            aria-label={plainTextFromRich(o.text) || o.id}
                            onChange={() => set(q.id, [o.id])}
                            className="mt-0.5 size-4 shrink-0 accent-primary"
                          />
                          <span
                            aria-hidden="true"
                            data-option-prefix={`${o.id.toUpperCase()}.`}
                            className="option-prefix font-bold text-foreground shrink-0 text-xs"
                          />
                          <span className="min-w-0 flex-1 text-xs text-foreground/90">
                            <RichText
                              text={o.text}
                              dataImages={q.images}
                              imageOffset={optionImageOffsets.get(o.id) ?? 0}
                            />
                          </span>

                          {/* 选项右侧标注器：标准答案 / 排除答案 / AI判定 / 用户已选 */}
                          <div className="flex flex-wrap items-center gap-1.5 shrink-0 ml-auto">
                            {badges.isStandard && (
                              <Chip size="sm" color="success">
                                标准答案
                              </Chip>
                            )}
                            {badges.isExcluded && (
                              <Chip size="sm" color="danger">
                                排除答案
                              </Chip>
                            )}
                            {badges.isAiJudged && (
                              <Chip size="sm" color="accent">
                                AI判定
                              </Chip>
                            )}
                            {isRadioChecked && (
                              <span className="inline-flex items-center gap-1 text-[11px] font-semibold text-primary">
                                <LuCircleCheck aria-hidden="true" /> 已选
                              </span>
                            )}
                          </div>
                        </label>
                      );
                    })}
                  </div>
                ) : q.kind === "multiple" ? (
                  <div
                    role="group"
                    aria-label={`第 ${i + 1} 题答案`}
                    className="grid grid-cols-[minmax(0,1fr)] gap-2"
                  >
                    {q.options.map((o) => {
                      const badges = getOptionBadges(q, o.id, o.text, answers[q.id] ?? []);
                      const isBoxChecked = getSelectedCheckboxValues(q).includes(o.id);
                      const borderStyle = badges.isStandard
                        ? "border-success/50 bg-success/10"
                        : badges.isExcluded
                          ? "border-danger/40 bg-danger/5 opacity-85"
                          : badges.isAiJudged
                            ? "border-accent/50 bg-accent/10"
                            : isBoxChecked
                              ? "border-primary/50 bg-primary/10"
                              : "border-separator/40 bg-surface/30 hover:border-separator";

                      return (
                        <Checkbox
                          key={o.id}
                          value={o.id}
                          aria-label={plainTextFromRich(o.text) || o.id}
                          checked={isBoxChecked}
                          disabled={disabled || quiz.stage === "passed" || questionLocked}
                          onChange={(e: any) => {
                            const checked = Boolean(e.detail?.checked ?? e.target?.checked);
                            const current = getSelectedCheckboxValues(q);
                            const next = checked
                              ? [...current.filter((x) => x !== o.id), o.id]
                              : current.filter((x) => x !== o.id);
                            set(q.id, next);
                          }}
                          className={`flex items-start gap-2.5 rounded-lg border p-2.5 transition-colors cursor-pointer ${borderStyle}`}
                        >
                          <span
                            aria-hidden="true"
                            data-option-prefix={`${o.id.toUpperCase()}.`}
                            className="option-prefix font-bold text-foreground shrink-0 text-xs"
                          />
                          <span className="min-w-0 flex-1 text-xs text-foreground/90">
                            <RichText
                              text={o.text}
                              dataImages={q.images}
                              imageOffset={optionImageOffsets.get(o.id) ?? 0}
                            />
                          </span>

                          {/* 选项右侧标注器：标准答案 / 排除答案 / AI判定 / 用户已选 */}
                          <div className="flex flex-wrap items-center gap-1.5 shrink-0 ml-auto">
                            {badges.isStandard && (
                              <Chip size="sm" color="success">
                                标准答案
                              </Chip>
                            )}
                            {badges.isExcluded && (
                              <Chip size="sm" color="danger">
                                排除答案
                              </Chip>
                            )}
                            {badges.isAiJudged && (
                              <Chip size="sm" color="accent">
                                AI判定
                              </Chip>
                            )}
                            {isBoxChecked && (
                              <span className="inline-flex items-center gap-1 text-[11px] font-semibold text-primary">
                                <LuCircleCheck aria-hidden="true" /> 已选
                              </span>
                            )}
                          </div>
                        </Checkbox>
                      );
                    })}
                  </div>
                ) : q.blanks > 1 ? (
                  Array.from({ length: q.blanks }, (_, blank) => {
                    const stdText = passedAnswers[blank] || bankReview?.answers[blank];
                    const aiText = aiReview?.answers[blank];

                    return (
                      <div key={blank} className="space-y-1.5">
                        <div className="flex items-center justify-between text-xs font-medium w-full">
                          <span>
                            第 {i + 1} 题 · 第 {blank + 1} 空
                          </span>
                          <div className="flex items-center gap-1.5 shrink-0">
                            {stdText && (
                              <Chip size="sm" color="success">
                                标准答案: {stripHtml(stdText)}
                              </Chip>
                            )}
                            {!stdText && aiText && (
                              <Chip size="sm" color="accent">
                                AI判定: {stripHtml(aiText)}
                              </Chip>
                            )}
                          </div>
                        </div>
                        <TextField
                          type="multiline"
                          label={`第 ${i + 1} 题 · 第 ${blank + 1} 空`}
                          value={answers[q.id]?.[blank] ?? ""}
                          disabled={disabled || quiz.stage === "passed" || questionLocked}
                          {...bindField((value) => {
                            const values = Array.from(
                              { length: q.blanks },
                              (_, j) => answers[q.id]?.[j] ?? "",
                            );
                            values[blank] = value;
                            set(q.id, values);
                          })}
                          className="w-full"
                        />
                      </div>
                    );
                  })
                ) : (
                  <div className="space-y-1.5">
                    <div className="flex items-center justify-between text-xs font-medium w-full">
                      <span>第 {i + 1} 题作答</span>
                      <div className="flex items-center gap-1.5 shrink-0">
                        {quiz.stage !== "passed" && (
                          <Button
                            size="xs"
                            variant="tonal"
                            disabled={disabled || questionLocked}
                            onClick={() => void handleSubjectiveAi(q)}
                          >
                            <LuSparkles className="mr-1 text-accent size-3.5" /> AI 解答
                          </Button>
                        )}
                        {(passedAnswers[0] || bankReview?.answers[0]) && (
                          <Chip size="sm" color="success">
                            标准答案: {stripHtml(passedAnswers[0] || bankReview!.answers[0])}
                          </Chip>
                        )}
                        {!passedAnswers[0] && !bankReview?.answers[0] && aiReview?.answers[0] && (
                          <Chip size="sm" color="accent">
                            AI判定: {stripHtml(aiReview.answers[0])}
                          </Chip>
                        )}
                      </div>
                    </div>
                    <TextField
                      type="multiline"
                      label={`第 ${i + 1} 题作答`}
                      value={answers[q.id]?.[0] ?? ""}
                      disabled={disabled || quiz.stage === "passed" || questionLocked}
                      {...bindField((value) => set(q.id, [value]))}
                      className="w-full"
                    />
                  </div>
                )}

                {/* 题库命中说明 / AI 推荐解析或错误排除说明（如果有） */}
                {reviews
                  .filter(
                    (r) =>
                      r.questionId === q.id &&
                      (r.message.length > 0 || Object.keys(r.probabilities).length > 0),
                  )
                  .map((review, j) => (
                    <div
                      key={j}
                      className={`grid min-w-0 grid-cols-[minmax(0,1fr)] gap-1 rounded-lg border p-2.5 text-xs ${
                        review.message.includes("排除")
                          ? "border-danger/30 bg-danger/5 text-danger"
                          : review.message.includes("题库") || review.message.includes("标准答案")
                            ? "border-success/35 bg-success/10 text-foreground"
                            : review.message.includes("理由") || review.message.includes("解析")
                              ? "border-accent/35 bg-accent/10 text-foreground"
                              : "border-accent/25 bg-accent/5 text-muted"
                      }`}
                    >
                      <p className="font-medium [overflow-wrap:anywhere] text-foreground whitespace-pre-wrap">
                        {review.message}
                      </p>
                      {Object.keys(review.probabilities).length > 0 && (
                        <p className="text-[11px] text-muted">
                          概率分布：
                          {Object.entries(review.probabilities)
                            .map(([id, p]) => {
                              const opt = q.options.find((o) => o.id === id);
                              return `${opt ? opt.id.toUpperCase() : id}: ${(p * 100).toFixed(1)}%`;
                            })
                            .join(" · ")}
                        </p>
                      )}
                    </div>
                  ))}
                {answerSources[q.id]?.source === "ai" &&
                  answerSources[q.id].reason &&
                  !reviews.some(
                    (r) => r.questionId === q.id && r.message.includes(answerSources[q.id].reason!),
                  ) && (
                    <p className="[overflow-wrap:anywhere] text-xs text-accent whitespace-pre-wrap">
                      {answerSources[q.id].reason}
                    </p>
                  )}
              </div>
            );
          })}
      </div>

      {/* 3. 操作按钮作为 Footer，固定在底部不随题目滚动 */}
      {quiz.taskId && (
        <div className="shrink-0 border-t border-separator/40 p-3 sm:p-4 flex flex-wrap items-center justify-between gap-2 bg-surface/90 backdrop-blur">
          <div className="flex items-center gap-2 text-xs text-muted">
            {isExam && quiz.stage !== "passed" && (
              <span>
                未作答: {quiz.questions.filter((q) => (answers[q.id]?.length ?? 0) === 0).length} /{" "}
                {quiz.questions.length} 题
              </span>
            )}
          </div>

          <div className="flex flex-wrap items-center gap-2">
            {quiz.stage === "awaitingChoice" && (
              <Button variant="tonal" disabled={disabled} onClick={() => setManual(true)}>
                自主答题
              </Button>
            )}

            <div className="flex flex-wrap items-center gap-2">
              <Button
                disabled={disabled || quiz.questions.length === 0 || quiz.stage === "passed"}
                onClick={() => void handleActionWithModal("matchQa", "题库匹配流程")}
              >
                匹配题库
              </Button>
              <Button
                disabled={disabled || quiz.questions.length === 0 || quiz.stage === "passed"}
                onClick={() => void handleActionWithModal("generate", "AI 智能答题流程")}
              >
                {isExam ? "AI 智能答题" : "AI 答题"}
              </Button>
              {isExam && mcpBuffer && Object.keys(mcpBuffer.answers).length > 0 && (
                <Button
                  variant="tonal"
                  disabled={disabled || quiz.stage === "passed"}
                  onClick={() => setMcpReviewOpen(true)}
                >
                  应用 MCP 修改
                </Button>
              )}
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <Button
                variant="tonal"
                disabled={disabled || quiz.questions.length === 0 || quiz.stage === "passed"}
                onClick={() => void handleUploadDraft()}
              >
                {isExam ? "保存草稿" : "上传草稿"}
              </Button>
              <Button
                variant="filled"
                disabled={
                  disabled || dryRun || quiz.questions.length === 0 || quiz.stage === "passed"
                }
                onClick={() => {
                  if (isExam) {
                    setConfirmSubmitOpen(true);
                  } else {
                    void handleActionWithModal("submit", "测验提交与确认流程");
                  }
                }}
              >
                {isExam ? "提交试卷" : "提交答案"}
              </Button>
            </div>

            <div className="flex items-center gap-1">
              <Button
                variant="text"
                disabled={busy || running}
                onClick={() =>
                  void (portalAction === "open" ? handleOpenPortal() : handleSyncPortal())
                }
              >
                {portalAction === "open" ? "在官网打开试卷" : "同步官网试卷数据"}
              </Button>
              <Button
                variant="text"
                disabled={busy || running}
                onClick={() =>
                  void (portalAction === "open" ? handleSyncPortal() : handleOpenPortal())
                }
              >
                {portalAction === "open" ? "同步官网" : "在官网打开"}
              </Button>
            </div>
          </div>
        </div>
      )}

      {dryRun && <p className="text-xs text-muted px-4 pb-2">预览模式：草稿不会提交到官网。</p>}

      {/* 2. 点击匹配题库、AI 答题等时弹出的运行流程与会话调用 Modal */}
      {Boolean(actionModal) &&
        typeof document !== "undefined" &&
        createPortal(
          <Dialog
            open={Boolean(actionModal)}
            headline={actionModal?.title || "测验运行流程"}
            className="max-w-2xl dialog-no-close"
            onClose={() => {
              if (isModalFinished) setActionModal(null);
            }}
          >
            <div className="grid grid-cols-[minmax(0,1fr)] gap-4 p-4 text-sm max-h-[70vh] overflow-y-auto">
              <div className="rounded-xl border border-separator/50 bg-surface/40 p-4 grid gap-2.5">
                <div className="flex items-center justify-between text-xs text-muted">
                  <span>当前执行状态</span>
                  <span
                    className={`font-mono ${isModalFinished ? "text-success font-semibold" : "text-accent"}`}
                  >
                    {isModalFinished ? "已完成" : "进行中"}
                  </span>
                </div>
                <p className="font-medium text-foreground">
                  {actionModal?.summary ||
                    quiz.message ||
                    (isModalFinished ? "流程已处理完成" : "正在处理测验任务...")}
                </p>
                {!isModalFinished && (
                  <>
                    {actionModal?.progress?.stage === "ai" ? (
                      <Progress variant="linear" indeterminate aria-label="题库匹配进度" />
                    ) : (
                      <Progress
                        variant="linear"
                        value={
                          actionModal?.progress && actionModal.progress.total > 0
                            ? Math.round(
                                (actionModal.progress.current / actionModal.progress.total) * 100,
                              )
                            : 0
                        }
                        max={100}
                        aria-label="题库匹配进度"
                      />
                    )}
                    <p className="text-xs text-muted">
                      {actionModal?.progress?.stage === "ai" && "正在调用 AI 答题…"}
                      {actionModal?.progress?.stage === "tasks" &&
                        `正在读取课程题组（${actionModal.progress.current}/${actionModal.progress.total}）`}
                      {actionModal?.progress?.stage === "questions" &&
                        `正在保存课程题目（${actionModal.progress.current}/${actionModal.progress.total}）`}
                      {actionModal?.progress?.stage === "matching" &&
                        `正在本地匹配（${actionModal.progress.current}/${actionModal.progress.total}）`}
                      {!actionModal?.progress && "正在准备题库…"}
                    </p>
                  </>
                )}
              </div>

              <div className="grid gap-2 text-xs">
                <span className="font-semibold text-muted">执行流程步骤：</span>
                <div className="grid gap-2.5 pl-2 border-l-2 border-separator/60">
                  <div className="flex items-center gap-2">
                    <span className="size-4 rounded-full bg-success/20 text-success flex items-center justify-center text-[10px] font-bold">
                      ✓
                    </span>
                    <span className="text-foreground">
                      已提取试卷结构（共 {quiz.questions.length} 道题目）
                    </span>
                  </div>

                  <div className="flex items-center gap-2">
                    {actionModal?.type === "matchQa" ? (
                      <>
                        {!isModalFinished ? (
                          <span className="size-4 rounded-full bg-accent/20 text-accent flex items-center justify-center text-[10px] animate-spin font-bold">
                            ●
                          </span>
                        ) : (
                          <span className="size-4 rounded-full bg-success/20 text-success flex items-center justify-center text-[10px] font-bold">
                            ✓
                          </span>
                        )}
                        <span className="flex items-center gap-1 text-foreground">
                          <LuDatabase aria-hidden="true" />{" "}
                          {isModalFinished
                            ? "已完成题库平台比对与答案匹配"
                            : "连接题库平台比对特征向量与答案"}
                        </span>
                      </>
                    ) : actionModal?.type === "generate" ? (
                      <>
                        {!isModalFinished ? (
                          <span className="size-4 rounded-full bg-accent/20 text-accent flex items-center justify-center text-[10px] animate-spin font-bold">
                            ●
                          </span>
                        ) : (
                          <span className="size-4 rounded-full bg-success/20 text-success flex items-center justify-center text-[10px] font-bold">
                            ✓
                          </span>
                        )}
                        <span className="flex items-center gap-1 text-foreground">
                          <LuBot aria-hidden="true" />{" "}
                          {isModalFinished
                            ? liveSessions.length === 0
                              ? actionModal?.summary && actionModal.summary.length > 0
                                ? actionModal.summary
                                : "无需向 AI 发起请求"
                              : "调用 AI 模型计算题目语义与选项概率已完成"
                            : "调用 AI 模型计算题目语义与选项概率"}
                        </span>
                      </>
                    ) : (
                      <>
                        {!isModalFinished ? (
                          <span className="size-4 rounded-full bg-accent/20 text-accent flex items-center justify-center text-[10px] animate-spin font-bold">
                            ●
                          </span>
                        ) : (
                          <span className="size-4 rounded-full bg-success/20 text-success flex items-center justify-center text-[10px] font-bold">
                            ✓
                          </span>
                        )}
                        <span className="flex items-center gap-1 text-foreground">
                          <LuSparkles aria-hidden="true" />{" "}
                          {isModalFinished
                            ? "答案草稿已提交至服务端判题确认"
                            : "提交答案草稿至服务端判题确认"}
                        </span>
                      </>
                    )}
                  </div>

                  <div className="flex items-center gap-2">
                    {!isModalFinished ? (
                      <span className="size-4 rounded-full bg-muted/20 text-muted flex items-center justify-center text-[10px] font-bold">
                        3
                      </span>
                    ) : (
                      <span className="size-4 rounded-full bg-success/20 text-success flex items-center justify-center text-[10px] font-bold">
                        ✓
                      </span>
                    )}
                    <span className="text-foreground">完成防乱序选项对齐并更新试卷作答</span>
                  </div>
                </div>
              </div>

              {/* 1 & 2. AI 会话调用 session 流式与分批合并展示 */}
              {actionModal?.type === "generate" && (
                <div className="rounded-xl border border-separator/50 bg-surface/30 p-3.5 grid gap-3 mt-1">
                  <div className="flex items-center justify-between text-xs font-semibold text-foreground">
                    <span className="flex items-center gap-1.5">
                      <LuBot className="text-accent text-sm" aria-hidden="true" /> AI 会话调用
                      Session
                      {liveSessions.length > 0 ? ` (批次数量: ${liveSessions.length})` : ""}
                    </span>
                    {liveSessions[0]?.model && (
                      <span className="font-mono text-muted text-[11px]">
                        模型: {liveSessions[0].model}
                      </span>
                    )}
                  </div>

                  {liveSessions.length > 0 ? (
                    <div className="max-h-64 overflow-y-auto space-y-2.5 pr-1">
                      {liveSessions.map((session, sIdx) => {
                        const isBatchPending = session.status === "pending";
                        const isBatchError = session.status === "error";

                        return (
                          <details
                            key={session.batchIndex || sIdx}
                            className={`rounded-lg border p-2.5 text-xs grid gap-1.5 transition-colors ${
                              isBatchPending
                                ? "border-accent/40 bg-accent/5 animate-pulse"
                                : isBatchError
                                  ? "border-danger/40 bg-danger/5"
                                  : "border-separator/40 bg-surface/50 open:border-accent/40"
                            }`}
                            open={isBatchPending || sIdx === liveSessions.length - 1}
                          >
                            <summary className="font-medium text-foreground cursor-pointer flex items-center justify-between select-none">
                              <div className="flex items-center gap-2">
                                {isBatchPending ? (
                                  <LoadingIndicator size={16} aria-label="处理中" />
                                ) : isBatchError ? (
                                  <span className="text-danger font-bold text-xs">✕</span>
                                ) : (
                                  <span className="text-success font-bold text-xs">✓</span>
                                )}
                                <span className="font-semibold">
                                  批次 {session.batchIndex} (共 {session.questionIds?.length || 1}{" "}
                                  题)
                                </span>
                              </div>
                              <span className="text-[11px] font-mono text-accent shrink-0">
                                {isBatchPending
                                  ? session.response
                                    ? "正在实时响应与工具调用..."
                                    : "正在请求模型..."
                                  : isBatchError
                                    ? "调用失败"
                                    : `已生成 ${Object.keys(session.answers || {}).length} 题答案`}
                              </span>
                            </summary>

                            <div className="mt-1 text-[11px] text-muted">
                              <span>包含题目：</span>
                              <span className="font-mono">
                                {session.questionTitles?.join("、 ") ||
                                  session.questionIds?.join(", ")}
                              </span>
                            </div>

                            <div className="grid grid-cols-[minmax(0,1fr)] gap-2 pt-2 border-t border-separator/30 text-[11px]">
                              <div>
                                <span className="font-semibold text-muted">
                                  发送给 AI 的提示词 (Prompt):
                                </span>
                                <pre className="mt-1 p-2 rounded bg-background/80 font-mono text-[10px] overflow-x-auto whitespace-pre-wrap text-muted max-h-36">
                                  {session.prompt}
                                </pre>
                              </div>

                              <div>
                                <div className="flex items-center justify-between font-semibold text-muted mb-1">
                                  <span>
                                    {isBatchPending
                                      ? "AI 实时响应与工具调用 (Live):"
                                      : "AI 原始回复内容 (Response):"}
                                  </span>
                                  {isBatchPending && (
                                    <span className="flex items-center gap-1.5 text-accent text-[10px] font-normal">
                                      <LoadingIndicator size={16} /> 实时交互中...
                                    </span>
                                  )}
                                </div>
                                {session.response ? (
                                  <pre className="p-2 rounded bg-background/80 font-mono text-[10px] overflow-x-auto whitespace-pre-wrap text-accent font-medium max-h-48 scroll-smooth border border-accent/20">
                                    {session.response}
                                  </pre>
                                ) : isBatchPending ? (
                                  <div className="flex items-center gap-2 text-muted italic text-[11px] py-1.5 p-2 rounded bg-background/40">
                                    <LoadingIndicator size={16} />{" "}
                                    正在向模型发起请求，等待首字或工具调用...
                                  </div>
                                ) : null}
                              </div>

                              {session.error && (
                                <div className="text-danger text-[11px] p-2 rounded bg-danger/10 border border-danger/20">
                                  错误: {session.error}
                                </div>
                              )}
                            </div>
                          </details>
                        );
                      })}
                    </div>
                  ) : isModalFinished ? (
                    <div className="text-xs text-success flex items-center gap-2 p-3 bg-success/10 border border-success/30 rounded-lg">
                      <LuCircleCheck className="text-success shrink-0" aria-hidden="true" />
                      <span>
                        {quiz.questions.length > 0
                          ? actionModal?.summary && actionModal.summary.length > 0
                            ? actionModal.summary
                            : "无需向 AI 发起请求。"
                          : "本测验试卷题目列表为空，无需向 AI 发起请求。"}
                      </span>
                    </div>
                  ) : (
                    <div className="text-xs text-muted font-mono flex items-center gap-2 p-3 bg-surface/40 rounded-lg">
                      <LoadingIndicator size={16} /> 正在准备向 AI 模型发送测验题目并等待会话响应...
                    </div>
                  )}
                </div>
              )}
            </div>
            <div slot="actions">
              <Button
                variant="filled"
                disabled={!isModalFinished}
                onClick={() => setActionModal(null)}
              >
                {!isModalFinished
                  ? "正在处理中..."
                  : isExam
                    ? "确认并返回作答"
                    : "查看试卷与作答结果"}
              </Button>
            </div>
          </Dialog>,
          document.body,
        )}
      {/* 确认交卷弹窗 (用于考试模式) */}
      {confirmSubmitOpen &&
        typeof document !== "undefined" &&
        createPortal(
          <Dialog
            open={confirmSubmitOpen}
            headline="确认提交试卷？"
            className="max-w-md"
            onClose={() => setConfirmSubmitOpen(false)}
          >
            <div className="space-y-3 p-4">
              <p className="text-sm font-medium">提交后将记录最终成绩并不可撤销。</p>
              {unansweredCount > 0 ? (
                <Banner status="danger">
                  <Banner.Title>仍有未作答题目！</Banner.Title>
                  <Banner.Description>
                    当前试卷共 {quiz.questions.length} 题，仍有 {unansweredCount} 题未填写答案。
                  </Banner.Description>
                </Banner>
              ) : (
                <Banner status="success">
                  <Banner.Title>所有题目均已作答</Banner.Title>
                  <Banner.Description>
                    共 {quiz.questions.length} 题，确认提交吗？
                  </Banner.Description>
                </Banner>
              )}
            </div>
            <div slot="actions" className="flex justify-end gap-2">
              <Button variant="tonal" onClick={() => setConfirmSubmitOpen(false)}>
                取消
              </Button>
              <Button
                className="button-danger"
                variant="filled"
                disabled={disabled || quiz.stage === "passed"}
                onClick={() => {
                  setConfirmSubmitOpen(false);
                  void handleActionWithModal("submit", "试卷提交流程");
                }}
              >
                确认提交
              </Button>
            </div>
          </Dialog>,
          document.body,
        )}
      {mcpBuffer && (
        <McpAnswerReviewDialog
          open={mcpReviewOpen}
          questions={quiz.questions}
          currentAnswers={answers}
          buffer={mcpBuffer}
          onClose={() => setMcpReviewOpen(false)}
          busy={mcpPending}
          onApply={() => void applyMcpBuffer()}
          onDiscard={() => void discardMcpBuffer()}
        />
      )}
    </>
  );
}
