import type { AiProtocol, AiVendor } from "../../ai/types";

export { DEFAULT_QA_SERVER_URL } from "./constants";

export type UoocCourse = {
  id: string;
  title: string;
  semester: string;
  organization: string;
  weeks: string;
  endDate?: string;
  status?: string;
};
export type UoocSettings = {
  concurrency: number;
  reportIntervalSec: number;
  speedMultiplier: number;
  dryRun: boolean;
  discussionEnabled?: boolean;
  discussionContent?: string;
  discussionIntervalMin?: number;
  qaServerUrl?: string;
};
export type UoocTaskStatus =
  | "queued"
  | "running"
  | "paused"
  | "stopped"
  | "awaitingLogin"
  | "systemPaused"
  | "completed"
  | "dryRun"
  | "blocked"
  | "failed"
  | "awaitingDecision";
export type UoocVideo = {
  resourceId: string;
  title: string;
  status: UoocTaskStatus;
  position: number;
  duration: number | null;
  message: string;
  taskType?: "video" | "quiz" | string;
  taskId?: string | null;
};
export type UoocTask = {
  course: UoocCourse;
  accountId: string;
  desiredRunning: boolean;
  status: UoocTaskStatus;
  message: string;
  videos: UoocVideo[];
  generation: number;
};
export type UoocSnapshot = {
  revision: number;
  session: "checking" | "ready" | "loginRequired" | "networkError" | "loggingIn";
  user: { id: string; name: string } | null;
  courses: UoocCourse[];
  settings: UoocSettings;
  tasks: UoocTask[];
  message: string;
  logs: string[];
  progress?: Record<string, ProgressEntry>;
  checkins?: Record<string, CheckinState>;
  quizzes?: Record<string, QuizState>;
  discussions?: Record<string, DiscussionCourseState>;
  discussionCooldownUntilMs?: number | null;
};
export type DiscussionCourseState = {
  status: "idle" | "waitingCooldown" | "eligible" | "sending" | "completed" | "skipped" | "failed";
  message: string;
  updatedAtMs: number;
  lastTid?: string | null;
  lastSentAtMs?: number | null;
};
export type ProgressMetric = {
  percent: number | null;
  count: number | null;
  total: number | null;
  weight?: number | null;
  score?: number | null;
  averageScore?: number | null;
};
export type Attendance = "notRequired" | "complete" | "today" | "needed" | "unknown";
export type CourseProgress = {
  totalPercent: number | null;
  video: ProgressMetric;
  test: ProgressMetric;
  homework: ProgressMetric;
  signin: ProgressMetric;
  discussion?: ProgressMetric;
  exam?: ProgressMetric;
  weightedPercent?: number | null;
  weightedPartial?: boolean;
  weightTotal?: number | null;
  score?: number | null;
  weightedScore?: number | null;
  videoMinutes?: number | null;
  discussionPosts?: number | null;
  discussionReplies?: number | null;
  signinWeight: number | null;
  signinTime: string | null;
  attendance: Attendance;
};
export type ProgressEntry = {
  data: CourseProgress | null;
  updatedAtMs: number | null;
  refreshing: boolean;
  error: string | null;
};
export type CheckinState = {
  id: string;
  status: "queued" | "submitting" | "verifying" | "succeeded" | "skipped" | "cancelled" | "failed";
  source: "automatic" | "manual";
  message: string;
  updatedAtMs: number;
};
export const attendanceText: Record<Attendance, string> = {
  notRequired: "无需签到",
  complete: "签到已完成",
  today: "今日已签到",
  needed: "待签到",
  unknown: "签到状态未知",
};
export const checkinActive = (state?: CheckinState) =>
  !!state && ["queued", "submitting", "verifying"].includes(state.status);
export const taskStatus: Record<UoocTaskStatus, string> = {
  queued: "等待执行",
  running: "运行中",
  paused: "已暂停",
  stopped: "已停止",
  awaitingLogin: "等待登录",
  systemPaused: "系统暂停",
  completed: "已完成",
  dryRun: "预览完成",
  blocked: "前置任务未完成",
  failed: "未完成",
  awaitingDecision: "等待测验处理",
};
export function newerSnapshot(previous: UoocSnapshot | undefined, next: UoocSnapshot) {
  return !previous || next.revision >= previous.revision ? next : previous;
}
export function isUoocSnapshot(value: unknown): value is UoocSnapshot {
  return (
    !!value &&
    typeof value === "object" &&
    "revision" in value &&
    typeof value.revision === "number" &&
    "courses" in value &&
    Array.isArray(value.courses) &&
    "tasks" in value &&
    Array.isArray(value.tasks)
  );
}

export type QuizMode = "yolo" | "approval" | "supervised";
export type QuizStage =
  | "idle"
  | "preparing"
  | "generating"
  | "awaitingChoice"
  | "awaitingApproval"
  | "submitting"
  | "verifying"
  | "passed"
  | "failed"
  | "manual"
  | "disabled";
export type QuestionImage = {
  pic_id?: string;
  picId?: string;
  url: string;
};

export type QuizQuestion = {
  id: string;
  text: string;
  kind: "single" | "multiple" | "text" | "subjective";
  options: { id: string; text: string }[];
  blanks: number;
  images: string[];
  /** 官网原始题型代码（40/50 等）；缺失时后端回退到启发式判定 */
  questionTypeCode?: string | null;
};
export type QuizAnswers = Record<string, string[]>;

/** 题库预匹配进度阶段：读取题组、保存题目、本地匹配、AI 答题。 */
export type QaPrepareStage = "tasks" | "questions" | "matching" | "ai";
/** prepare_uooc_paper_qa 通过 Channel 推送的进度事件。 */
export interface QaPrepareProgress {
  stage: QaPrepareStage;
  current: number;
  total: number;
  message: string;
}
/** 题库预匹配统计信息。 */
export interface QaPrepareStats {
  taskGroups: number;
  questionsLoaded: number;
  matched: number;
}
/** 题库预匹配结果中的单题评审信息（与 QuizState.reviews 同形，避免循环依赖）。 */
export type QaReview = {
  questionId: string;
  answers: string[];
  probabilities: Record<string, number>;
  message: string;
};
/** 题库预匹配的单题结构化信息：锁定状态、置信度与模糊匹配证据。 */
export interface QaMatchInfo {
  /** 是否为准确/锁定匹配（前端据此锁定题目、跳过 AI） */
  locked: boolean;
  /** 匹配置信度 0..1（精确命中为 1.0） */
  confidence: number;
  /** 是否精确 ID 命中 */
  exact: boolean;
  /** 未锁定模糊匹配的辅助答案证据（供 AI prompt 参考） */
  supportingAnswers?: string[];
  /** 未锁定模糊匹配的参考题干（供 AI prompt 参考） */
  referenceStem?: string;
}
/** 未锁定的题库模糊匹配证据，按题注入 AI prompt 作为辅助论据。 */
export interface QaMatchEvidence {
  /** 题目 ID，用于在批次内定位对应题目 */
  qid: string;
  /** 题库给出的辅助答案 */
  supportingAnswers: string[];
  /** 题库中相似题目的参考题干 */
  referenceStem: string;
  /** 模糊匹配置信度 0..1 */
  confidence: number;
}
/** prepare_uooc_paper_qa 的返回结果。 */
export interface QaPrepareResult {
  answers: QuizAnswers;
  reviews: QaReview[];
  wrongOptions: QuizAnswers;
  stats: QaPrepareStats;
  /** 题号到本地题库匹配信息（可选，兼容旧缓存与测试） */
  matches?: Record<string, QaMatchInfo>;
}
export type AiSessionEntry = {
  batchIndex: number;
  questionIds: string[];
  questionTitles: string[];
  model: string;
  prompt: string;
  response: string;
  answers: Record<string, string[]>;
  status: "pending" | "completed" | "error";
  error?: string | null;
};
export type QuizState = {
  accountId: string;
  cid: string;
  taskId: string;
  resourceId: string;
  title: string;
  mode: QuizMode;
  stage: QuizStage;
  revision: number;
  questions: QuizQuestion[];
  answers: QuizAnswers;
  reviews: {
    questionId: string;
    answers: string[];
    probabilities: Record<string, number>;
    message: string;
  }[];
  message: string;
  gated: boolean;
  videoComplete: boolean;
  passed: string[];
  aiSessions?: AiSessionEntry[];
  studentAnswers?: QuizAnswers;
  correctAnswers?: QuizAnswers;
  wrongAnswers?: QuizAnswers;
  /** 官网逐题判分结果（对/错、得分），仅用于已提交试卷展示。 */
  questionResults?: QuestionResults;
};

/** 单题判分展示数据：correct 表示是否拿到满分，部分得分时 earned < total。 */
export type QuestionOutcome = {
  correct: boolean;
  earned?: number;
  total?: number;
};

export type QuestionResults = Record<string, QuestionOutcome>;

export type ExamTask = {
  id: string;
  title: string;
  cid: string;
  courseName: string;
  startTime: string;
  endTime: string;
  limitTime: number;
  status: number;
  statusText?: string;
  statusCode?: number;
  canDo?: boolean;
  canView?: boolean;
  canEval?: boolean;
  chance: number;
  submitCount: number;
  score?: number | null;
  paperId?: string | null;
  taskId: string;
  chapterText?: string | null;
  sectionText?: string | null;
};

export type ExamPaper = {
  taskId: string;
  title: string;
  cid: string;
  limitTime: number;
  questions: QuizQuestion[];
  answers: QuizAnswers;
  studentAnswers?: QuizAnswers;
  correctAnswers?: QuizAnswers;
  wrongAnswers?: QuizAnswers;
  /** 官网逐题判分结果（对/错、得分），仅用于已提交试卷展示。 */
  questionResults?: QuestionResults;
  reviews: {
    questionId: string;
    answers: string[];
    probabilities: Record<string, number>;
    message: string;
  }[];
  isSubmitted: boolean;
};

export type HomeworkTask = {
  id: string;
  title: string;
  cid: string;
  courseName: string;
  startTime: string;
  endTime: string;
  status: number;
  statusText?: string;
  statusCode?: number;
  canDo?: boolean;
  canView?: boolean;
  canEval?: boolean;
  chance: number;
  submitCount: number;
  score?: number | null;
  paperId?: string | null;
  taskId: string;
  hasEval: boolean;
  evalStatus?: string | null;
  chapterText?: string | null;
  sectionText?: string | null;
  resId?: string | null;
  commitTime?: string | null;
  doTime?: string | null;
};

export type PeerSubmission = {
  evalId: string;
  studentTaskId?: string | null;
  answers: QuizAnswers;
  content: string;
  score?: number | null;
  comments?: string | null;
  isEvaluated: boolean;
};

export type PeerEvalTask = {
  cid: string;
  tid: string;
  title: string;
  courseName: string;
  startTime: string;
  endTime: string;
  totalCount: number;
  completedCount: number;
  submissions: PeerSubmission[];
};

export type ReferenceExample = {
  questionId: string;
  stem: string;
  answers: string[];
  similarity: number;
};
export type UoocAiProvider = {
  id: string;
  name: string;
  vendor: AiVendor;
  protocol: AiProtocol;
  baseUrl: string;
  model: string;
  modelName: string;
  hasKey: boolean;
  builtin: boolean;
};
export type UoocAiConfig = {
  provider: UoocAiProvider | null;
  batchSize: number;
  reasoningEffort: string;
  includeReasoning: boolean;
  webSearch: boolean;
  defaultMode: QuizMode;
};

export type CourseTaskItem =
  | {
      id: string;
      kind: "video";
      video: UoocVideo;
    }
  | {
      id: string;
      kind: "quiz";
      quiz: QuizState;
    };

export function isCourseTaskCompleted(task: UoocTask, progressEntry?: ProgressEntry): boolean {
  return (
    task.status === "completed" ||
    progressEntry?.data?.video.percent === 100 ||
    (task.videos.length > 0 && task.videos.every((v) => v.status === "completed"))
  );
}

export function buildCourseTaskItems(videos: UoocVideo[] = [], quiz?: QuizState): CourseTaskItem[] {
  const items: CourseTaskItem[] = videos.map((v) => {
    const isQuiz = v.taskType === "quiz" || (!v.duration && v.title.includes("测验"));
    if (isQuiz) {
      const isCompleted = v.status === "completed";
      const itemQuiz: QuizState = {
        accountId: quiz?.accountId ?? "",
        cid: quiz?.cid ?? "",
        taskId: v.taskId ?? "",
        resourceId: v.resourceId,
        title: v.title,
        mode: quiz?.mode ?? "supervised",
        stage: isCompleted
          ? "passed"
          : quiz?.resourceId === v.resourceId
            ? quiz.stage
            : "awaitingApproval",
        revision: quiz?.resourceId === v.resourceId ? quiz.revision : 1,
        questions: quiz?.resourceId === v.resourceId ? quiz.questions : [],
        answers: quiz?.resourceId === v.resourceId ? quiz.answers : {},
        reviews: quiz?.resourceId === v.resourceId ? quiz.reviews : [],
        message: isCompleted
          ? "当前测验已由服务端确认完成"
          : quiz?.resourceId === v.resourceId
            ? quiz.message
            : "",
        gated: quiz?.gated ?? false,
        videoComplete: isCompleted,
        passed: isCompleted ? [v.resourceId] : (quiz?.passed ?? []),
      };
      return {
        id: `quiz-${v.resourceId}`,
        kind: "quiz",
        quiz: itemQuiz,
      };
    }
    return {
      id: `video-${v.resourceId}`,
      kind: "video",
      video: v,
    };
  });

  if (
    !quiz ||
    quiz.stage === "disabled" ||
    (!quiz.taskId && !quiz.title && quiz.stage === "idle") ||
    items.some(
      (item) =>
        item.kind === "quiz" &&
        (item.quiz.resourceId === quiz.resourceId || item.quiz.taskId === quiz.taskId),
    )
  ) {
    return items;
  }

  const quizItem: CourseTaskItem = {
    id: `quiz-${quiz.cid}-${quiz.resourceId || quiz.taskId || "current"}`,
    kind: "quiz",
    quiz,
  };

  if (quiz.videoComplete) {
    return [...items, quizItem];
  }

  if (quiz.gated) {
    let lastCompletedIdx = -1;
    for (let i = items.length - 1; i >= 0; i--) {
      const item = items[i];
      const isDone =
        item.kind === "video" ? item.video.status === "completed" : item.quiz.stage === "passed";
      if (isDone) {
        lastCompletedIdx = i;
        break;
      }
    }
    if (lastCompletedIdx === -1) {
      return [quizItem, ...items];
    }
    const result = [...items];
    result.splice(lastCompletedIdx + 1, 0, quizItem);
    return result;
  }

  const firstIncompleteIdx = items.findIndex((item) => {
    return item.kind === "video" ? item.video.status !== "completed" : item.quiz.stage !== "passed";
  });
  if (firstIncompleteIdx !== -1) {
    const result = [...items];
    result.splice(firstIncompleteIdx, 0, quizItem);
    return result;
  }

  return [...items, quizItem];
}

export type LocalBankAnswer = {
  id?: number;
  values: unknown[];
  isCorrect: boolean;
  source: string;
  confidence: number;
};

export type LocalBankQuestion = {
  cid: string;
  tid: string;
  questionId: string;
  questionType: string;
  type?: string;
  stem?: string | null;
  options?: { id: string; text: string }[] | null;
  blanks?: number | null;
  answers?: LocalBankAnswer[];
  correctAnswers?: string[];
  images?: QuestionImage[];
  uploaded: boolean;
  updatedAtMs: number;
  courseName?: string | null;
  taskName?: string | null;
};
