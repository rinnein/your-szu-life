import { Fragment, useCallback, useEffect, useMemo, useState } from "react";
import { createPortal } from "react-dom";
import { invoke } from "@tauri-apps/api/core";
import { Dialog, LoadingIndicator, Button } from "material/react";
import { createTaskChannel } from "../../tauri-channel";
import { Banner, toast } from "../../ui";
import { errorMessage } from "../../async-state";
import { openPublicUrl } from "../../app-content/external";
import { usePaperSubmissionWatcher } from "../state/use-paper-submission-watcher";
import { usePortalAnswerSync } from "../state/use-portal-answer-sync";
import {
  QuizPanel,
  getQuizCacheKey,
  getQuizSourcesKey,
  loadQuizCache,
  loadQuizSources,
  mergeAnswersByPriority,
  saveQuizCache,
  saveQuizSources,
  type QuizReview,
} from "../quiz/QuizPanel";
import type {
  AiSessionEntry,
  ExamPaper,
  ExamTask,
  HomeworkTask,
  QaMatchEvidence,
  QaPrepareProgress,
  QaPrepareResult,
  QuizAnswers,
  QuizQuestion,
  QuizState,
} from "../state/types";

function sameAnswerSet(a: string[] | undefined, b: string[] | undefined): boolean {
  const left = (a ?? []).map((v) => String(v).trim()).sort();
  const right = (b ?? []).map((v) => String(v).trim()).sort();
  if (left.length !== right.length) return false;
  return left.every((v, i) => v === right[i]);
}

interface ExamPaperModalProps {
  exam: ExamTask | HomeworkTask | null;
  isOpen: boolean;
  onClose: () => void;
  onSubmitted?: () => void;
  isHomework?: boolean;
}

export function ExamPaperModal({
  exam,
  isOpen,
  onClose,
  onSubmitted,
  isHomework = false,
}: ExamPaperModalProps) {
  const [loading, setLoading] = useState(false);
  const [paper, setPaper] = useState<ExamPaper | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [evalRequiredAlert, setEvalRequiredAlert] = useState<string | null>(null);
  const [captchaRequiredAlert, setCaptchaRequiredAlert] = useState<string | null>(null);
  const [shareConfirmOpen, setShareConfirmOpen] = useState(false);
  const [shareLink, setShareLink] = useState<string | null>(null);
  const [sharing, setSharing] = useState(false);
  const [watchEnabled, setWatchEnabled] = useState(false);
  const [bankReviews, setBankReviews] = useState<QuizState["reviews"]>([]);

  const loadPaper = async () => {
    if (!exam) return;
    setLoading(true);
    setError(null);
    try {
      const fetched = await invoke<ExamPaper>("get_uooc_exam_paper", {
        cid: exam.cid,
        taskId: exam.taskId,
      });
      // 按来源优先级合并本地缓存，避免「从官网同步」把用户手选/解锁/AI/题库锁定的答案覆盖掉。
      // 已提交试卷的官方差异字段（correctAnswers/wrongAnswers/reviews）只用于展示，
      // 不参与合并；用户实际提交的作答（studentAnswers，即 fetched.answers）优先保留。
      const cacheKey = getQuizCacheKey(exam.cid, exam.cid, exam.taskId, exam.taskId);
      const merged = mergeAnswersByPriority(
        loadQuizCache(cacheKey) ?? {},
        loadQuizSources(getQuizSourcesKey(cacheKey)),
        fetched.answers,
        {},
        fetched.questions,
      );
      const res: ExamPaper = {
        ...fetched,
        answers: merged.answers,
        studentAnswers: fetched.isSubmitted ? fetched.answers : undefined,
      };
      setPaper(res);
    } catch (err: unknown) {
      const msg = typeof err === "string" ? err : "无法加载试卷数据";
      setError(msg);
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    setShareConfirmOpen(false);
    setShareLink(null);
    setSharing(false);
    if (!isOpen || !exam) {
      setPaper(null);
      setError(null);
      setEvalRequiredAlert(null);
      setCaptchaRequiredAlert(null);
      setBankReviews([]);
      setWatchEnabled(false);
      return;
    }
    void loadPaper();
  }, [isOpen, exam?.cid, exam?.taskId]);

  // 防作弊心跳由后端持有 30 秒定时器，组件只负责 start/stop。
  useEffect(() => {
    if (!isOpen || !exam || !paper || paper.isSubmitted) return;
    void invoke("start_uooc_exam_heartbeat", {
      cid: exam.cid,
      taskId: exam.taskId,
    }).catch(() => {});
    return () => {
      void invoke("stop_uooc_exam_heartbeat", {
        cid: exam.cid,
        taskId: exam.taskId,
      }).catch(() => {});
    };
  }, [isOpen, exam?.cid, exam?.taskId, paper?.isSubmitted]);

  // 将 ExamPaper 转为 QuizState 适配 QuizPanel
  const quizState: QuizState | null = useMemo(() => {
    if (!paper || !exam) return null;
    return {
      accountId: exam.cid,
      cid: exam.cid,
      taskId: exam.taskId,
      resourceId: exam.taskId,
      title: paper.title || exam.title,
      mode: "supervised",
      stage: paper.isSubmitted ? "passed" : "awaitingApproval",
      revision: 1,
      questions: paper.questions,
      answers: paper.answers,
      reviews: [...(paper.reviews ?? []), ...bankReviews],
      message: paper.isSubmitted ? "试卷已提交（仅供查看）" : "试卷加载完成",
      gated: false,
      videoComplete: true,
      studentAnswers: paper.studentAnswers ?? paper.answers,
      correctAnswers: paper.correctAnswers,
      wrongAnswers: paper.wrongAnswers,
      questionResults: paper.questionResults,
      passed: paper.isSubmitted ? [exam.taskId] : [],
    };
  }, [paper, exam, bankReviews]);

  // 已提交试卷：只查题库命中说明用于差异展示，不覆盖用户实际作答与官网标准答案。
  useEffect(() => {
    if (!paper?.isSubmitted || paper.questions.length === 0) {
      setBankReviews([]);
      return;
    }
    let cancelled = false;
    void invoke<[QuizAnswers, QuizState["reviews"], QuizAnswers]>(
      "get_uooc_qa_reviews_for_questions",
      { questions: paper.questions },
    )
      .then(([, reviews]) => {
        if (!cancelled) setBankReviews(reviews ?? []);
      })
      .catch(() => {
        if (!cancelled) setBankReviews([]);
      });
    return () => {
      cancelled = true;
    };
  }, [paper?.isSubmitted, paper?.questions]);

  const handleSubmitted = useCallback(() => {
    setWatchEnabled(false);
    setCaptchaRequiredAlert(null);
    void loadPaper();
    onSubmitted?.();
  }, [exam?.cid, exam?.taskId, onSubmitted]);

  usePaperSubmissionWatcher({
    cid: exam?.cid,
    taskId: exam?.taskId,
    enabled: watchEnabled && Boolean(exam?.cid && exam?.taskId),
    onSubmitted: handleSubmitted,
  });

  // 官网答卷页上的作答改动实时回填到软件侧（仅未提交试卷）。
  const portalSyncKey = useMemo(
    () => (exam ? getQuizCacheKey(exam.cid, exam.cid, exam.taskId, exam.taskId) : ""),
    [exam?.cid, exam?.taskId],
  );
  usePortalAnswerSync({
    cid: exam?.cid,
    taskId: exam?.taskId,
    enabled: watchEnabled && Boolean(paper && !paper.isSubmitted && portalSyncKey),
    onAnswers: (answers) => {
      if (!paper || paper.isSubmitted || !portalSyncKey) return;
      // 只把真正发生变化的题目标记为「用户修改」，避免仅打开官网就解锁全部题目。
      const merged = { ...paper.answers };
      const changed: string[] = [];
      for (const [qid, value] of Object.entries(answers)) {
        if (!sameAnswerSet(paper.answers[qid], value)) {
          merged[qid] = value;
          changed.push(qid);
        }
      }
      if (changed.length === 0) return;
      setPaper((prev) => (prev ? { ...prev, answers: merged, studentAnswers: merged } : prev));
      saveQuizCache(portalSyncKey, merged);
      const sourcesKey = getQuizSourcesKey(portalSyncKey);
      const sources = { ...loadQuizSources(sourcesKey) };
      for (const qid of changed) {
        sources[qid] = { source: "user-unlocked", locked: false };
      }
      saveQuizSources(sourcesKey, sources);
    },
  });

  const enableWatch = useCallback(() => setWatchEnabled(true), []);

  const submitOwnAnswers = async () => {
    if (!exam?.cid || !exam?.taskId) return;
    setSharing(true);
    try {
      const url = await invoke<string>("share_uooc_own_answers", {
        cid: exam.cid,
        taskId: exam.taskId,
      });
      setShareLink(url);
      toast.success("已生成题单分享链接");
    } catch (err: unknown) {
      toast.danger("分享我的作答失败", { description: errorMessage(err) });
    } finally {
      setSharing(false);
    }
  };

  const prepareQa = async (
    questions: QuizQuestion[],
    onProgress: (p: QaPrepareProgress) => void,
  ): Promise<QaPrepareResult> => {
    const channel = createTaskChannel<QaPrepareProgress>(onProgress);
    return invoke<QaPrepareResult>("prepare_uooc_paper_qa", {
      cid: exam?.cid,
      questions,
      onProgress: channel,
    });
  };

  if (!isOpen || typeof document === "undefined") return null;

  return (
    <Fragment>
      {createPortal(
        <Dialog
          open={isOpen}
          headline={exam?.title || "考核试卷"}
          className="max-w-4xl"
          onClose={onClose}
        >
          <div className="flex flex-col max-h-[85vh] overflow-y-auto">
            {loading && (
              <div className="flex flex-col items-center justify-center p-12 space-y-4">
                <LoadingIndicator size={40} aria-label="正在加载试卷" />
                <p className="text-sm text-muted">正在加载试卷内容与题目...</p>
              </div>
            )}
            {!loading && error && (
              <div className="flex flex-col items-center justify-center p-12 space-y-4">
                <p className="text-sm text-danger font-medium">{error}</p>
                <Button variant="tonal" size="xs" onClick={() => void loadPaper()}>
                  重试
                </Button>
              </div>
            )}
            {!loading && !error && quizState && exam && (
              <div className="flex flex-wrap items-center justify-end gap-2 px-4 pt-2">
                {(paper?.isSubmitted || quizState.stage === "passed") && (
                  <Button
                    size="xs"
                    variant="tonal"
                    disabled={sharing}
                    onClick={() => {
                      setShareLink(null);
                      setShareConfirmOpen(true);
                    }}
                  >
                    分享我的作答
                  </Button>
                )}
              </div>
            )}
            {!loading && !error && quizState && exam && (
              <QuizPanel
                quiz={quizState}
                isExam={!isHomework}
                limitTime={paper?.limitTime || ("limitTime" in exam ? exam.limitTime : 0) || 0}
                warningAlert={
                  evalRequiredAlert ? (
                    <Banner status="warning" className="mb-2">
                      <Banner.Title>提示：需要先完成课程教学评价</Banner.Title>
                      <Banner.Description>{evalRequiredAlert}</Banner.Description>

                      <Button
                        size="xs"
                        variant="tonal"
                        onClick={() => {
                          enableWatch();
                          void invoke("open_uooc_task_portal", { taskId: exam.taskId });
                        }}
                      >
                        前往官网完成评价
                      </Button>
                    </Banner>
                  ) : null
                }
                onMatchQa={async (questions: QuizQuestion[]) => {
                  const res = await invoke<[QuizAnswers, QuizReview[]]>("match_uooc_paper_qa", {
                    questions,
                  });
                  return { answers: res[0], reviews: res[1] };
                }}
                onPrepareQa={prepareQa}
                onSolveAi={async (
                  questions: QuizQuestion[],
                  onSessionEntry?: (entry: AiSessionEntry) => void,
                  wrongOptions?: QuizAnswers,
                  qaEvidence?: QaMatchEvidence[],
                ) => {
                  const channel = createTaskChannel<AiSessionEntry>((entry) => {
                    onSessionEntry?.(entry);
                  });
                  const res = await invoke<[QuizAnswers, QuizReview[]]>("solve_uooc_paper_ai", {
                    questions,
                    wrongOptions: wrongOptions ?? {},
                    onEvent: channel,
                    qaMatchEvidence: qaEvidence ?? [],
                  });
                  return { answers: res[0], reviews: res[1] };
                }}
                onSaveDraft={async (answers: QuizAnswers) => {
                  await invoke("save_uooc_exam_draft", {
                    cid: exam.cid,
                    taskId: exam.taskId,
                    answers,
                    questions: paper!.questions,
                  });
                }}
                onSubmit={async (answers: QuizAnswers) => {
                  try {
                    await invoke("submit_uooc_exam", {
                      cid: exam.cid,
                      taskId: exam.taskId,
                      answers,
                      questions: paper!.questions,
                    });
                    toast.success("试卷已成功提交");
                    onSubmitted?.();
                  } catch (err: unknown) {
                    const msg =
                      typeof err === "string"
                        ? err
                        : (err as { message?: string })?.message || "提交失败";
                    if (msg.includes("课程评价") || msg.includes("请先完成课程评价")) {
                      setEvalRequiredAlert(msg);
                    } else if (
                      msg.includes("人机验证") ||
                      msg.includes("业务码 110") ||
                      msg.includes("业务码 107")
                    ) {
                      setCaptchaRequiredAlert(msg);
                      // 后端已尝试暂存答案，这里不重新抛出，避免重复的 danger toast。
                      return;
                    }
                    throw err;
                  }
                }}
                onOpenPortal={async () => {
                  // 已提交试卷是「查看答卷」：不启用提交轮询，否则会立即触发一次多余同步。
                  if (!paper?.isSubmitted) enableWatch();
                  await invoke("open_uooc_task_portal", { taskId: exam.taskId });
                }}
                onSyncPortal={async () => {
                  await loadPaper();
                }}
                onGenerateSubjective={async (question: QuizQuestion) => {
                  return await invoke<string>("generate_uooc_subjective", {
                    stem: question.text,
                    question,
                    context: null,
                    referenceExamples: null,
                  });
                }}
                onClose={onClose}
              />
            )}
          </div>
        </Dialog>,
        document.body,
      )}
      {captchaRequiredAlert &&
        typeof document !== "undefined" &&
        createPortal(
          <Dialog
            open
            role="alertdialog"
            headline="需要人机验证"
            aria-label="需要人机验证"
            className="max-w-md dialog-no-close"
          >
            <Banner status="warning">
              <Banner.Description>
                请在打开的官网页面完成验证码并提交试卷；答案可能已暂存，具体以官网为准。完成后可同步状态。
              </Banner.Description>
            </Banner>
            <div slot="actions" className="flex flex-wrap justify-end gap-2 w-full">
              <Button
                variant="tonal"
                onClick={() => {
                  handleSubmitted();
                }}
              >
                我已在官网完成
              </Button>
              <Button
                variant="filled"
                onClick={() => {
                  enableWatch();
                  void invoke("open_uooc_task_portal", { taskId: exam?.taskId });
                  setCaptchaRequiredAlert(null);
                }}
              >
                前往官网完成验证并提交
              </Button>
            </div>
          </Dialog>,
          document.body,
        )}
      {shareConfirmOpen &&
        createPortal(
          <Dialog
            open={shareConfirmOpen}
            headline="分享我的作答"
            className="max-w-md"
            onClose={() => setShareConfirmOpen(false)}
          >
            <div className="space-y-3 p-4 text-sm">
              <Banner status="info">
                <Banner.Description>
                  仅打包并分享你本人作答的题目与选项，不包含官网标准答案、分数或批改结果；内容发布到题库分享隔离区，不会污染公共题库。
                </Banner.Description>
              </Banner>
              {shareLink && (
                <div className="rounded-inner border border-separator/50 p-3 break-all">
                  <div className="text-xs text-muted mb-1">分享链接</div>
                  <button
                    type="button"
                    className="underline text-left"
                    onClick={() => void openPublicUrl(shareLink)}
                  >
                    {shareLink}
                  </button>
                </div>
              )}
            </div>
            {!shareLink && (
              <div slot="actions" className="flex justify-end gap-2">
                <Button variant="filled" disabled={sharing} onClick={() => void submitOwnAnswers()}>
                  {sharing ? "正在分享..." : "确认分享"}
                </Button>
              </div>
            )}
          </Dialog>,
          document.body,
        )}
    </Fragment>
  );
}
