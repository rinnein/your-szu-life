/** @vitest-environment jsdom */
import "@testing-library/jest-dom/vitest";
import { hostOf, typeInto } from "../../ui/testing";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vite-plus/test";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  QuizPanel,
  type AnswerSourceMap,
  type QuizPanelProps,
  answerSourceRank,
  getQuizCacheKey,
  getQuizSourcesKey,
  loadQuizCache,
  loadQuizSources,
  mergeAnswersByPriority,
  saveQuizCache,
  saveQuizSources,
  sourceFromReview,
  stripHtml,
} from "./QuizPanel";
import type {
  QaPrepareProgress,
  QaPrepareResult,
  QuizAnswers,
  QuizState,
  UoocSnapshot,
} from "../state/types";
type SolveAi = NonNullable<QuizPanelProps["onSolveAi"]>;
/** 声明入参类型的 onSolveAi mock：否则 vi.fn 推断为零元函数，mock.calls 索引会报错。 */
function solveAiMock(impl: SolveAi) {
  return vi.fn(impl);
}
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const { submissionHandlers } = vi.hoisted(() => ({
  submissionHandlers: [] as Array<(event: { payload: { cid: string; taskId: string } }) => void>,
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, handler: (event: { payload: unknown }) => void) => {
    if (event === "uooc-paper-submitted") {
      submissionHandlers.push(
        handler as (event: { payload: { cid: string; taskId: string } }) => void,
      );
    }
    return Promise.resolve(() => {});
  }),
}));
beforeEach(() => {
  vi.clearAllMocks();
  submissionHandlers.length = 0;
  localStorage.clear();
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
});
afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.unstubAllGlobals();
});
function quiz(): QuizState {
  return {
    accountId: "7",
    cid: "42",
    taskId: "99",
    resourceId: "21",
    title: "测验",
    mode: "approval",
    stage: "awaitingApproval",
    revision: 7,
    questions: [
      {
        id: "q1",
        text: "2+2?",
        kind: "single",
        options: [
          { id: "a", text: "4" },
          { id: "b", text: "5" },
        ],
        blanks: 0,
        images: [],
      },
    ],
    answers: { q1: ["b"] },
    reviews: [],
    message: "请确认答案",
    gated: true,
    videoComplete: false,
    passed: [],
  };
}
function twoQuestionQuiz(): QuizState {
  return {
    ...quiz(),
    questions: [
      ...quiz().questions,
      {
        id: "q2",
        text: "3+3?",
        kind: "single",
        options: [
          { id: "a", text: "6" },
          { id: "b", text: "7" },
        ],
        blanks: 0,
        images: [],
      },
    ],
    answers: {},
    reviews: [],
    message: "",
  };
}

function response(q: QuizState): UoocSnapshot {
  return {
    revision: 20,
    session: "ready",
    user: { id: "7", name: "测试" },
    courses: [],
    tasks: [],
    settings: {
      concurrency: 3,
      reportIntervalSec: 20,
      speedMultiplier: 2,
      dryRun: false,
      discussionEnabled: true,
      discussionContent: "要好好学习",
      discussionIntervalMin: 30,
    },
    message: "",
    logs: [],
    quizzes: { "7/42": q },
  };
}
it("submits the edited answers with the newly saved approval revision", async () => {
  const q = quiz();
  vi.mocked(invoke).mockImplementation(async (name) =>
    name === "save_uooc_quiz_answers"
      ? response({ ...q, revision: 8, answers: { q1: ["a"] } })
      : response({ ...q, revision: 9, stage: "submitting" }),
  );
  render(<QuizPanel quiz={q} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />);
  fireEvent.click(screen.getByRole("radio", { name: "4" }));
  fireEvent.click(screen.getByRole("button", { name: "提交答案" }));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("control_uooc_quiz", {
      cid: "42",
      revision: 8,
      action: "submit",
    }),
  );
  expect(invoke).toHaveBeenCalledWith("save_uooc_quiz_answers", {
    cid: "42",
    revision: 7,
    answers: { q1: ["a"] },
  });
});
it("renders the answer-page action buttons as real buttons outside any m-button-group", () => {
  render(
    <QuizPanel quiz={quiz()} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />,
  );
  const labels = ["匹配题库", "AI 答题", "上传草稿", "提交答案"];
  for (const label of labels) {
    const button = hostOf(screen.getByRole("button", { name: label }));
    expect(button, `${label} 应当是一个真实渲染的按钮`).not.toBeNull();
    expect(
      button!.closest("m-button-group"),
      `${label} 不应被放进会丢弃子按钮的 m-button-group`,
    ).toBeNull();
  }
});

it.each([0, null, undefined])("disables answering when quiz weight is %s", (weight) => {
  render(
    <QuizPanel quiz={quiz()} active={false} dryRun={false} weight={weight} onSnapshot={vi.fn()} />,
  );
  expect(screen.getByRole("button", { name: "AI 答题" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "提交答案" })).toBeDisabled();
  expect(screen.getByRole("radio", { name: "4" })).toBeDisabled();
});
it("supervision waits for an explicit choice and dry-run cannot submit", () => {
  render(
    <QuizPanel
      quiz={{ ...quiz(), stage: "awaitingChoice", mode: "supervised" }}
      active={false}
      dryRun
      weight={20}
      onSnapshot={vi.fn()}
    />,
  );
  expect(screen.queryByRole("radio")).not.toBeInTheDocument();
  expect(invoke).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "自主答题" }));
  expect(screen.getByRole("radio", { name: "4" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "提交答案" })).toBeDisabled();
});

it("calls control_uooc_quiz with matchQa action when clicking 匹配题库", async () => {
  const q = quiz();
  vi.mocked(invoke).mockResolvedValue(response(q));
  render(<QuizPanel quiz={q} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />);
  const matchBtn = screen.getByRole("button", { name: "匹配题库" });
  expect(matchBtn).toBeEnabled();
  fireEvent.click(matchBtn);
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("control_uooc_quiz", {
      cid: "42",
      revision: 7,
      action: "matchQa",
    }),
  );
});

it("allows clicking 查看测验 to force fetch completed quiz when quiz is passed", async () => {
  const passedQuiz: QuizState = {
    ...quiz(),
    stage: "passed",
    message: "当前测验已由服务端确认完成",
    questions: [],
    answers: {},
  };
  const onSnapshot = vi.fn();
  vi.mocked(invoke).mockResolvedValue(
    response({
      ...passedQuiz,
      questions: [
        {
          id: "q1",
          text: "微积分定理证明",
          kind: "single",
          options: [{ id: "a", text: "4" }],
          blanks: 0,
          images: [],
        },
      ],
      answers: { q1: ["a"] },
    }),
  );

  render(
    <QuizPanel
      quiz={passedQuiz}
      active={false}
      dryRun={false}
      weight={20}
      onSnapshot={onSnapshot}
    />,
  );
  const viewBtn = screen.getByRole("button", { name: "查看测验" });
  expect(viewBtn).toBeEnabled();
  fireEvent.click(viewBtn);

  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("fetch_uooc_completed_quiz", {
      cid: "42",
      taskId: "99",
      resourceId: "21",
    }),
  );
  expect(onSnapshot).toHaveBeenCalled();
});

it("displays question type chip, option label badges beside options and no bottom annotation", () => {
  render(
    <QuizPanel quiz={quiz()} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />,
  );

  // 1. Question type chip
  expect(screen.getByText("单选题")).toBeInTheDocument();
  // 2. Question index and ID
  expect(screen.getByText("第 1 题")).toBeInTheDocument();
  expect(screen.getByText("ID: q1")).toBeInTheDocument();
  // 3. Option labels (A., B.)
  // 选项前缀由 CSS 生成（不进入 DOM 文本，避免污染可访问名称），
  // 因此断言承载它的元素与内容，而不是纯文本节点。
  const prefix = document.querySelector("[data-option-prefix='A.']");
  expect(prefix).toBeInTheDocument();
  expect(document.querySelector("[data-option-prefix='B.']")).toBeInTheDocument();
  // 4. 标注器不在下方显示
  expect(screen.queryByText(/当前作答 \/ 匹配答案/)).not.toBeInTheDocument();
  expect(screen.queryByText(/标准答案：/)).not.toBeInTheDocument();
});

it("displays 标准答案 and 排除答案 beside options and selection modification does not alter standard answer", () => {
  const matchedQuiz: QuizState = {
    ...quiz(),
    answers: { q1: ["a"] },
    reviews: [
      {
        questionId: "q1",
        answers: ["a"],
        probabilities: {},
        message: "题库命中标准答案",
      },
      {
        questionId: "q1",
        answers: ["b"],
        probabilities: {},
        message: "题库已排除错误选项：b，请勿选择",
      },
    ],
  };

  render(
    <QuizPanel quiz={matchedQuiz} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />,
  );

  // Option A displays 标准答案, Option B displays 排除答案
  expect(screen.getByText("标准答案")).toBeInTheDocument();
  expect(screen.getByText("排除答案")).toBeInTheDocument();

  // Initially Option A has 已选
  expect(screen.getByText("已选")).toBeInTheDocument();

  // User clicks Option B to modify answer
  fireEvent.click(screen.getByRole("radio", { name: /5/ }));

  // 标准答案 MUST STILL be on Option A and NOT altered to Option B!
  expect(screen.getByText("标准答案")).toBeInTheDocument();
  expect(screen.getByText("排除答案")).toBeInTheDocument();
});

it("automatically selects option when bank matches standard answer even if answers was initially empty", () => {
  const matchedQuiz: QuizState = {
    ...quiz(),
    answers: {},
    reviews: [
      {
        questionId: "q1",
        answers: ["a"],
        probabilities: {},
        message: "题库命中标准答案",
      },
    ],
  };

  render(
    <QuizPanel quiz={matchedQuiz} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />,
  );

  // Option A automatically displays 标准答案 AND 已选
  expect(screen.getByText("标准答案")).toBeInTheDocument();
  expect(screen.getByText("已选")).toBeInTheDocument();
  const radioA = screen.getByRole("radio", { name: /4/ });
  expect(radioA).toBeChecked();
});

it("correctly displays student answers and exclusions without falsifying wrong options as standard answers in passed quiz", () => {
  const passedQuizWithWrongs: QuizState = {
    ...quiz(),
    stage: "passed",
    message: "测验已完成，得分：70.00 / 100.00 分",
    // q1 was answered correctly with option "a"
    // q2 was answered incorrectly with option "b", so answers does not contain q2!
    answers: { q1: ["a"] },
    studentAnswers: { q1: ["a"], q2: ["b"] },
    correctAnswers: { q1: ["a"], q2: ["a"] },
    wrongAnswers: { q2: ["b"] },
    questions: [
      {
        id: "q1",
        text: "第一道题目（做对）",
        kind: "single",
        options: [
          { id: "a", text: "正确选项内容" },
          { id: "b", text: "干扰项" },
        ],
        blanks: 0,
        images: [],
      },
      {
        id: "q2",
        text: "第二道题目（做错）",
        kind: "single",
        options: [
          { id: "a", text: "真·标准答案内容" },
          { id: "b", text: "用户选错的选项内容" },
        ],
        blanks: 0,
        images: [],
      },
    ],
    reviews: [
      {
        questionId: "q2",
        answers: ["b"],
        probabilities: {},
        message: "作答未得分，已排除错误选项：b",
      },
    ],
  };

  render(
    <QuizPanel
      quiz={passedQuizWithWrongs}
      active={false}
      dryRun={false}
      weight={20}
      onSnapshot={vi.fn()}
    />,
  );

  // 1. Overall score in message
  expect(screen.getByText("测验已完成，得分：70.00 / 100.00 分")).toBeInTheDocument();

  // 2. Q1 (correct): Option a has 标准答案 and 已选
  expect(screen.getAllByText("标准答案")).toHaveLength(2);

  // 3. Q2 (wrong): Option b has 排除答案 and 已选, and DOES NOT have 标准答案!
  expect(screen.getByText("排除答案")).toBeInTheDocument();
  expect(screen.getByText("作答未得分，已排除错误选项：b")).toBeInTheDocument();
});

it("pops up execution flow modal with AI session when clicking AI 答题", async () => {
  const q: QuizState = {
    ...quiz(),
    answers: {},
    aiSessions: [
      {
        batchIndex: 1,
        questionIds: ["q1"],
        questionTitles: ["2+2?"],
        model: "gpt-4o-mini",
        prompt: '{"question": "2+2?"}',
        response: '{"answers": {"q1": ["a"]}}',
        answers: { q1: ["a"] },
        status: "completed",
      },
    ],
  };
  vi.mocked(invoke).mockResolvedValue(response(q));
  render(<QuizPanel quiz={q} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />);

  const aiBtn = screen.getByRole("button", { name: "AI 答题" });
  fireEvent.click(aiBtn);

  // Execution flow modal appears with AI session details
  await waitFor(() => {
    expect(screen.getByText("AI 智能答题流程")).toBeInTheDocument();
    expect(screen.getByText(/AI 会话调用 Session/)).toBeInTheDocument();
    expect(screen.getByText(/模型: gpt-4o-mini/)).toBeInTheDocument();
    expect(screen.getByText('{"question": "2+2?"}')).toBeInTheDocument();
    expect(screen.getByText('{"answers": {"q1": ["a"]}}')).toBeInTheDocument();
  });
});

it("pops up execution flow modal when clicking 匹配题库", async () => {
  const q = quiz();
  vi.mocked(invoke).mockResolvedValue(response(q));
  render(<QuizPanel quiz={q} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />);

  const matchBtn = screen.getByRole("button", { name: "匹配题库" });
  fireEvent.click(matchBtn);

  // Execution flow modal appears
  await waitFor(() => {
    expect(screen.getByText("题库匹配流程")).toBeInTheDocument();
    expect(screen.getByText(/题库平台比对/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "查看试卷与作答结果" })).toBeInTheDocument();
  });
});

it("automatically caches selected radio option to localStorage upon modification", () => {
  const q = quiz();
  const cacheKey = getQuizCacheKey(q.accountId, q.cid, q.taskId, q.resourceId);
  expect(loadQuizCache(cacheKey)).toBeNull();

  render(<QuizPanel quiz={q} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />);
  fireEvent.click(screen.getByRole("radio", { name: "4" }));

  expect(loadQuizCache(cacheKey)).toEqual({ q1: ["a"] });
});

it("automatically caches multiple choice checkboxes to localStorage upon modification", () => {
  const multiQuiz: QuizState = {
    ...quiz(),
    questions: [
      {
        id: "q_multi",
        text: "下列哪些属于偶数？",
        kind: "multiple",
        options: [
          { id: "a", text: "2" },
          { id: "b", text: "3" },
          { id: "c", text: "4" },
        ],
        blanks: 0,
        images: [],
      },
    ],
    answers: { q_multi: ["a"] },
  };
  const cacheKey = getQuizCacheKey(
    multiQuiz.accountId,
    multiQuiz.cid,
    multiQuiz.taskId,
    multiQuiz.resourceId,
  );

  render(
    <QuizPanel quiz={multiQuiz} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />,
  );
  fireEvent.click(screen.getByRole("checkbox", { name: "4" }));

  const cached = loadQuizCache(cacheKey);
  expect(cached?.q_multi).toContain("a");
  expect(cached?.q_multi).toContain("c");
});

it("automatically caches fill-in-the-blank text to localStorage upon modification", () => {
  const textQuiz: QuizState = {
    ...quiz(),
    questions: [
      {
        id: "q_text",
        text: "中国的首都是______。",
        kind: "text",
        options: [],
        blanks: 1,
        images: [],
      },
    ],
    answers: {},
  };
  const cacheKey = getQuizCacheKey(
    textQuiz.accountId,
    textQuiz.cid,
    textQuiz.taskId,
    textQuiz.resourceId,
  );

  render(
    <QuizPanel quiz={textQuiz} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />,
  );
  // 填空题可能有多个空，取首个。
  const [textarea] = screen.getAllByRole("textbox");
  typeInto(textarea, "北京");

  expect(loadQuizCache(cacheKey)).toEqual({ q_text: ["北京"] });
});

it("restores cached answers from localStorage on mount", () => {
  const q = quiz();
  const cacheKey = getQuizCacheKey(q.accountId, q.cid, q.taskId, q.resourceId);
  saveQuizCache(cacheKey, { q1: ["a"] });

  render(<QuizPanel quiz={q} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />);
  const radioA = screen.getByRole("radio", { name: /4/ });
  expect(radioA).toBeChecked();
});

it("manually clicking 上传草稿 saves answers locally and uploads draft to uooc server", async () => {
  const q = quiz();
  vi.mocked(invoke).mockImplementation(async (name) => {
    if (name === "save_uooc_quiz_answers") {
      return response({ ...q, revision: 8, answers: { q1: ["a"] } });
    }
    if (name === "save_uooc_exam_draft") {
      return undefined;
    }
    return response(q);
  });

  render(<QuizPanel quiz={q} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />);
  fireEvent.click(screen.getByRole("radio", { name: "4" }));
  fireEvent.click(screen.getByRole("button", { name: "上传草稿" }));

  await waitFor(() => {
    expect(invoke).toHaveBeenCalledWith("save_uooc_quiz_answers", {
      cid: "42",
      revision: 7,
      answers: { q1: ["a"] },
    });
    expect(invoke).toHaveBeenCalledWith("save_uooc_exam_draft", {
      cid: "42",
      taskId: "99",
      answers: { q1: ["a"] },
      questions: q.questions,
    });
  });
});

it("automatically saves answers to server when modal closes (unmount) if answers were modified", async () => {
  const q = quiz();
  vi.mocked(invoke).mockResolvedValue(response({ ...q, revision: 8, answers: { q1: ["a"] } }));

  const { unmount } = render(
    <QuizPanel quiz={q} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />,
  );

  // Modify option
  fireEvent.click(screen.getByRole("radio", { name: "4" }));
  expect(invoke).not.toHaveBeenCalledWith("save_uooc_quiz_answers", expect.anything());

  // Modal closes (unmount)
  unmount();

  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("save_uooc_quiz_answers", {
      cid: "42",
      revision: 7,
      answers: { q1: ["a"] },
    }),
  );
});

it("does not save to server on unmount if answers were not modified", () => {
  const q = quiz();
  const { unmount } = render(
    <QuizPanel quiz={q} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />,
  );

  unmount();

  expect(invoke).not.toHaveBeenCalledWith("save_uooc_quiz_answers", expect.anything());
});

it("does not render a bottom 关闭 button in footer", () => {
  const q = quiz();
  render(
    <QuizPanel
      quiz={q}
      active={false}
      dryRun={false}
      weight={20}
      onSnapshot={vi.fn()}
      onClose={vi.fn()}
    />,
  );

  expect(screen.queryByRole("button", { name: "关闭" })).not.toBeInTheDocument();
});

it("opens portal on 在官网打开试卷 and automatically switches to 同步官网试卷数据 as preference", async () => {
  const q = quiz();
  vi.mocked(invoke).mockResolvedValue(response(q));
  render(<QuizPanel quiz={q} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />);

  const portalBtn = screen.getByRole("button", { name: "在官网打开试卷" });
  expect(portalBtn).toBeInTheDocument();
  fireEvent.click(portalBtn);

  await waitFor(() => {
    expect(invoke).toHaveBeenCalledWith("open_uooc_quiz_portal", { cid: "42" });
  });

  // Automatically switched to 同步官网试卷数据 as primary action
  await waitFor(() => {
    expect(screen.getByRole("button", { name: "同步官网试卷数据" })).toBeInTheDocument();
  });

  // Clicking 同步官网试卷数据 runs control("check")
  fireEvent.click(screen.getByRole("button", { name: "同步官网试卷数据" }));
  await waitFor(() => {
    expect(invoke).toHaveBeenCalledWith("control_uooc_quiz", {
      cid: "42",
      revision: 7,
      action: "check",
    });
  });
});

it("allows clicking 在官网打开试卷 even when quiz stage is passed and weight is 0", async () => {
  const passedQuiz: QuizState = {
    ...quiz(),
    stage: "passed",
    message: "当前测验已由服务端确认完成",
  };
  vi.mocked(invoke).mockResolvedValue(response(passedQuiz));
  render(
    <QuizPanel quiz={passedQuiz} active={false} dryRun={false} weight={0} onSnapshot={vi.fn()} />,
  );

  const portalBtns = screen.getAllByRole("button", { name: "在官网打开试卷" });
  expect(portalBtns.length).toBeGreaterThan(0);
  expect(portalBtns[0]).toBeEnabled();

  fireEvent.click(portalBtns[0]);

  await waitFor(() => {
    expect(invoke).toHaveBeenCalledWith("open_uooc_quiz_portal", { cid: "42" });
  });
});

it("displays AI reasoning and explanation under question when review contains 理由/解析", () => {
  const quizWithReasoning: QuizState = {
    ...quiz(),
    reviews: [
      {
        questionId: "q1",
        answers: ["a"],
        probabilities: {},
        message:
          "AI 模型 (deepseek-r1) 判定推荐答案\n理由/解析：根据微积分基本定理，连续函数必可积，故选A。",
      },
    ],
  };

  render(
    <QuizPanel
      quiz={quizWithReasoning}
      active={false}
      dryRun={false}
      weight={20}
      onSnapshot={vi.fn()}
    />,
  );
  expect(screen.getByText(/AI 模型 \(deepseek-r1\) 判定推荐答案/)).toBeInTheDocument();
  expect(screen.getByText(/理由\/解析：根据微积分基本定理/)).toBeInTheDocument();
});

it("accurately marks option badges and selects option when options contain HTML tags and bank/AI returns plain text", () => {
  const htmlTaggedQuiz: QuizState = {
    ...quiz(),
    answers: {},
    questions: [
      {
        id: "q_html",
        text: "<p>下列关于微积分说法正确的是？</p>",
        kind: "single",
        options: [
          { id: "A", text: "<p>连续函数一定可积</p>" },
          { id: "B", text: "<span>可积函数一定连续</span>" },
        ],
        blanks: 0,
        images: [],
      },
    ],
    reviews: [
      {
        questionId: "q_html",
        // Bank / AI returns plain text without HTML tags!
        answers: ["连续函数一定可积"],
        probabilities: {},
        message: "题库命中标准答案",
      },
    ],
  };

  render(
    <QuizPanel
      quiz={htmlTaggedQuiz}
      active={false}
      dryRun={false}
      weight={20}
      onSnapshot={vi.fn()}
    />,
  );

  // Option A with HTML tag <p> matches plain text "连续函数一定可积"
  expect(screen.getByText("标准答案")).toBeInTheDocument();
  expect(screen.getByText("已选")).toBeInTheDocument();
  const radioA = screen.getByRole("radio", { name: /连续函数一定可积/ });
  expect(radioA).toBeChecked();
});

it("automatically switches selected option to AI-judged answer upon AI judgment completion", async () => {
  // Initially user had selected option "b" (or initial default)
  const initialQuiz: QuizState = {
    ...quiz(),
    answers: { q1: ["b"] },
    reviews: [],
  };

  // After AI judgment, AI review determines option "a" is the recommendation
  const aiCompletedQuiz: QuizState = {
    ...initialQuiz,
    revision: 8,
    answers: { q1: ["a"] },
    reviews: [
      {
        questionId: "q1",
        answers: ["a"],
        probabilities: {},
        message: "AI 模型 (deepseek-r1) 判定推荐答案",
      },
    ],
  };

  vi.mocked(invoke).mockResolvedValue(response(aiCompletedQuiz));

  const onSnapshot = vi.fn();
  const { rerender } = render(
    <QuizPanel
      quiz={initialQuiz}
      active={false}
      dryRun={false}
      weight={20}
      onSnapshot={onSnapshot}
    />,
  );

  // Initially Option B is selected
  const radioB = screen.getByRole("radio", { name: /5/ });
  expect(radioB).toBeChecked();

  // User clicks AI 答题
  const aiBtn = screen.getByRole("button", { name: "AI 答题" });
  fireEvent.click(aiBtn);

  await waitFor(() => {
    expect(invoke).toHaveBeenCalledWith("control_uooc_quiz", {
      cid: "42",
      revision: 7,
      action: "generate",
    });
  });

  // Re-render with the snapshot returned by AI
  rerender(
    <QuizPanel
      quiz={aiCompletedQuiz}
      active={false}
      dryRun={false}
      weight={20}
      onSnapshot={onSnapshot}
    />,
  );

  // Close the execution modal to return to the paper view
  const viewResultBtn = await screen.findByRole("button", { name: "查看试卷与作答结果" });
  fireEvent.click(viewResultBtn);

  // Option A should now be automatically selected and marked with AI判定!
  await waitFor(() => {
    const radioA = screen.getByRole("radio", { name: /4/ });
    expect(radioA).toBeChecked();
    expect(screen.getByText("AI判定")).toBeInTheDocument();
  });
});

it("stripHtml accurately cleans nested tags, inline style attributes, and preserves math symbols", () => {
  // 1. Nested tags with style attributes
  expect(
    stripHtml(
      "<p style='margin:0;'><span style='color:red;'><strong>选项 A 内容</strong></span><br/></p>",
    ),
  ).toBe("选项 A 内容");

  // 2. Math inequality symbols are strictly preserved without being stripped
  expect(stripHtml("若 x < y 且 z > 0，则下列结论正确的是？")).toBe(
    "若 x < y 且 z > 0，则下列结论正确的是？",
  );

  // 3. Various HTML entities
  expect(stripHtml("第一空&nbsp;&amp;&nbsp;第二空 &lt; 第三空")).toBe("第一空 & 第二空 < 第三空");
});

it("supports toggling HTML tag visibility via the switch in modal header and matches options with nested tags", () => {
  const quizWithNestedTags: QuizState = {
    ...quiz(),
    answers: {},
    questions: [
      {
        id: "q_nested",
        text: "<p>根据定义，<span style='color:blue'><strong>连续函数</strong></span>具有什么性质？</p>",
        kind: "single",
        options: [
          {
            id: "A",
            text: "<p style='font-size:12px;'><span style='color:green;'><strong>一定可积</strong></span></p>",
          },
          { id: "B", text: "<span>不可积</span>" },
        ],
        blanks: 0,
        images: [],
      },
    ],
    reviews: [
      {
        questionId: "q_nested",
        answers: ["一定可积"],
        probabilities: {},
        message: "题库命中标准答案",
      },
    ],
  };

  const { container } = render(
    <QuizPanel
      quiz={quizWithNestedTags}
      active={false}
      dryRun={false}
      weight={20}
      onSnapshot={vi.fn()}
    />,
  );

  // 1. Nested tagged Option A correctly matches standard answer "一定可积"
  expect(screen.getByText("标准答案")).toBeInTheDocument();
  expect(screen.getByText("已选")).toBeInTheDocument();

  // 2. Switch for HTML tags exists in header and is checked by default
  const htmlTagSwitch = screen.getByRole("switch", { name: "显示 HTML 标签" });
  expect(htmlTagSwitch).toBeInTheDocument();
  expect(htmlTagSwitch).toBeChecked();

  // Dimmed tags are visible
  expect(container.querySelectorAll("[data-dimmed-tag='true']").length).toBeGreaterThan(0);

  // 3. Toggle switch to off: dimmed tags become hidden
  fireEvent.click(htmlTagSwitch);
  expect(htmlTagSwitch).not.toBeChecked();
  expect(container.querySelectorAll("[data-dimmed-tag='true']")).toHaveLength(0);

  // 4. Toggle switch back to on
  fireEvent.click(htmlTagSwitch);
  expect(htmlTagSwitch).toBeChecked();
  expect(container.querySelectorAll("[data-dimmed-tag='true']").length).toBeGreaterThan(0);
});

// --- Task 5: prematch + AI prefilter + progress UI ---

it("prepares local bank before AI and only sends unconfirmed questions", async () => {
  const prepare = vi.fn(
    async (_qs: unknown, onProgress: (p: QaPrepareProgress) => void): Promise<QaPrepareResult> => {
      onProgress({ stage: "tasks", current: 1, total: 1, message: "题组" });
      return {
        answers: { q1: ["a"] },
        reviews: [
          {
            questionId: "q1",
            answers: ["a"],
            probabilities: {},
            message: "题库命中",
          },
        ],
        wrongOptions: {},
        stats: { taskGroups: 1, questionsLoaded: 2, matched: 1 },
      };
    },
  );
  const solveAi = solveAiMock(async () => ({ answers: { q2: ["b"] }, reviews: [] }));
  render(
    <QuizPanel
      quiz={twoQuestionQuiz()}
      active={false}
      dryRun={false}
      weight={20}
      onPrepareQa={prepare}
      onSolveAi={solveAi}
      onSnapshot={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "AI 答题" }));
  await waitFor(() => {
    expect(prepare).toHaveBeenCalled();
    expect(solveAi).toHaveBeenCalledWith(
      expect.arrayContaining([expect.objectContaining({ id: "q2" })]),
      expect.any(Function),
      expect.any(Object),
      [],
      expect.objectContaining({ q1: ["a"] }), // 第 5 参为题库+AI 合并后的完整答案
    );
    expect(solveAi.mock.calls[0][0]).not.toContainEqual(expect.objectContaining({ id: "q1" }));
  });
});

it("passes fuzzy QA match evidence to AI but skips locked matches", async () => {
  vi.mocked(invoke).mockResolvedValue(response(twoQuestionQuiz()));
  const prepare = vi.fn(
    async (
      _qs: unknown,
      _onProgress: (p: QaPrepareProgress) => void,
    ): Promise<QaPrepareResult> => ({
      answers: { q1: ["a"] },
      reviews: [
        {
          questionId: "q1",
          answers: ["a"],
          probabilities: {},
          message: "题库单题精确命中 (来自本地题库)",
        },
      ],
      wrongOptions: {},
      stats: { taskGroups: 1, questionsLoaded: 2, matched: 2 },
      matches: {
        q1: {
          locked: true,
          confidence: 1,
          exact: true,
          supportingAnswers: ["a"],
          referenceStem: "锁定题参考题干",
        },
        q2: {
          locked: false,
          confidence: 0.82,
          exact: false,
          supportingAnswers: ["b", "a"],
          referenceStem: "模糊题参考题干",
        },
      },
    }),
  );
  const solveAi = solveAiMock(async () => ({ answers: { q2: ["a"] }, reviews: [] }));
  render(
    <QuizPanel
      quiz={twoQuestionQuiz()}
      active={false}
      dryRun={false}
      weight={20}
      onPrepareQa={prepare}
      onSolveAi={solveAi}
      onSnapshot={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "AI 答题" }));
  await waitFor(() => {
    expect(solveAi).toHaveBeenCalled();
  });
  const [questions, , , evidence] = solveAi.mock.calls[0];
  expect(questions.map((q: { id: string }) => q.id)).toEqual(["q2"]);
  expect(evidence).toEqual([
    {
      qid: "q2",
      supportingAnswers: ["b", "a"],
      referenceStem: "模糊题参考题干",
      confidence: 0.82,
    },
  ]);
});

it("prepares local bank when clicking 匹配题库 and merges matches into answers", async () => {
  const prepare = vi.fn(
    async (
      _qs: unknown,
      _onProgress: (p: QaPrepareProgress) => void,
    ): Promise<QaPrepareResult> => ({
      answers: { q1: ["a"] },
      reviews: [
        {
          questionId: "q1",
          answers: ["a"],
          probabilities: {},
          message: "题库单题精确命中 (来自本地题库)",
        },
      ],
      wrongOptions: {},
      stats: { taskGroups: 1, questionsLoaded: 1, matched: 1 },
    }),
  );
  render(
    <QuizPanel
      quiz={quiz()}
      active={false}
      dryRun={false}
      weight={20}
      onPrepareQa={prepare}
      onSnapshot={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "匹配题库" }));
  await waitFor(() => {
    expect(prepare).toHaveBeenCalled();
    expect(screen.getByText("题库匹配完成，本地题库命中 1 题答案")).toBeInTheDocument();
  });
});

it("still invokes control actions for course quizzes whose prepare returns void", async () => {
  vi.mocked(invoke).mockResolvedValue(response(quiz()));
  const prepare = vi.fn(async () => undefined);
  render(
    <QuizPanel
      quiz={quiz()}
      active={false}
      dryRun={false}
      weight={20}
      onPrepareQa={prepare}
      onSnapshot={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "匹配题库" }));
  await waitFor(() => {
    expect(prepare).toHaveBeenCalled();
    expect(invoke).toHaveBeenCalledWith(
      "control_uooc_quiz",
      expect.objectContaining({ action: "matchQa" }),
    );
  });
});

it("still calls control generate for course quizzes whose prepare returns void", async () => {
  vi.mocked(invoke).mockResolvedValue(response(quiz()));
  const prepare = vi.fn(async () => undefined);
  const solveAi = solveAiMock(async () => ({ answers: {}, reviews: [] }));
  render(
    <QuizPanel
      quiz={quiz()}
      active={false}
      dryRun={false}
      weight={20}
      onPrepareQa={prepare}
      onSolveAi={solveAi}
      onSnapshot={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "AI 答题" }));
  await waitFor(() => {
    expect(prepare).toHaveBeenCalled();
    expect(invoke).toHaveBeenCalledWith(
      "control_uooc_quiz",
      expect.objectContaining({ action: "generate" }),
    );
    expect(solveAi).not.toHaveBeenCalled();
  });
});

it("shows determinate progress from prepare stage callbacks", async () => {
  let emit: (p: QaPrepareProgress) => void = () => {};
  let resolvePrepare: (result: QaPrepareResult) => void = () => {};
  const prepare = vi.fn(
    async (_qs: unknown, onProgress: (p: QaPrepareProgress) => void): Promise<QaPrepareResult> => {
      emit = onProgress;
      return new Promise<QaPrepareResult>((resolve) => {
        resolvePrepare = resolve;
      });
    },
  );
  render(
    <QuizPanel
      quiz={quiz()}
      active={false}
      dryRun={false}
      weight={20}
      onPrepareQa={prepare}
      onSnapshot={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "匹配题库" }));
  await waitFor(() => expect(prepare).toHaveBeenCalled());
  await act(async () => {
    emit({ stage: "questions", current: 1, total: 4, message: "保存题目" });
  });
  expect(screen.getByRole("progressbar", { name: "题库匹配进度" })).toHaveAttribute(
    "aria-valuenow",
    "25",
  );
  expect(screen.getByText("正在保存课程题目（1/4）")).toBeInTheDocument();
  resolvePrepare({
    answers: {},
    reviews: [],
    wrongOptions: {},
    stats: { taskGroups: 2, questionsLoaded: 2, matched: 0 },
  });
});

it("shows an indeterminate AI progress stage after local bank prepare", async () => {
  let resolveAi: (result: {
    answers: Record<string, string[]>;
    reviews: never[];
  }) => void = () => {};
  let aiStarted: () => void = () => {};
  const started = new Promise<void>((resolve) => {
    aiStarted = resolve;
  });
  const prepare = vi.fn(
    async (_qs: unknown, onProgress: (p: QaPrepareProgress) => void): Promise<QaPrepareResult> => {
      onProgress({ stage: "matching", current: 2, total: 2, message: "本地匹配 2/2" });
      return {
        answers: {},
        reviews: [],
        wrongOptions: {},
        stats: { taskGroups: 1, questionsLoaded: 2, matched: 0 },
      };
    },
  );
  const solveAi = solveAiMock(async () => {
    aiStarted();
    return new Promise<{ answers: Record<string, string[]>; reviews: never[] }>((resolve) => {
      resolveAi = resolve;
    });
  });
  render(
    <QuizPanel
      quiz={twoQuestionQuiz()}
      active={false}
      dryRun={false}
      weight={20}
      onPrepareQa={prepare}
      onSolveAi={solveAi}
      onSnapshot={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "AI 答题" }));
  await started;
  await act(async () => {});
  expect(screen.getByText("正在调用 AI 答题…")).toBeInTheDocument();
  const bar = screen.getByRole("progressbar", { name: "题库匹配进度" });
  expect(bar).not.toHaveAttribute("aria-valuenow");
  await act(async () => {
    resolveAi({ answers: {}, reviews: [] });
  });
});

// --- Task B: per-question answer sources ---

it("persists user answer source to localStorage and shows 用户作答 chip after a click", () => {
  const q = quiz();
  const cacheKey = getQuizCacheKey(q.accountId, q.cid, q.taskId, q.resourceId);
  render(<QuizPanel quiz={q} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />);

  fireEvent.click(screen.getByRole("radio", { name: "4" }));

  expect(loadQuizSources(getQuizSourcesKey(cacheKey))).toEqual({ q1: { source: "user" } });
  expect(screen.getByText("用户作答")).toBeInTheDocument();
});

it("shows exact and fuzzy QA match chips from prepare reviews", async () => {
  const two = twoQuestionQuiz();
  const prepare = vi.fn(async (): Promise<QaPrepareResult> => ({
    answers: { q1: ["a"], q2: ["a"] },
    reviews: [
      {
        questionId: "q1",
        answers: ["a"],
        probabilities: {},
        message: "题库单题ID精确命中 (来自本地题库)",
      },
      {
        questionId: "q2",
        answers: ["a"],
        probabilities: {},
        message: "题库单题向量命中 (相似度 95%)",
      },
    ],
    wrongOptions: {},
    stats: { taskGroups: 1, questionsLoaded: 2, matched: 2 },
  }));
  render(
    <QuizPanel
      quiz={two}
      active={false}
      dryRun={false}
      weight={20}
      onPrepareQa={prepare}
      onSnapshot={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "匹配题库" }));

  await waitFor(() => {
    expect(screen.getByText("题库精确命中")).toBeInTheDocument();
    expect(screen.getByText("题库匹配 95%")).toBeInTheDocument();
  });
  const sources = loadQuizSources(
    getQuizSourcesKey(getQuizCacheKey(two.accountId, two.cid, two.taskId, two.resourceId)),
  );
  expect(sources.q1).toEqual({ source: "qa", exact: true });
  expect(sources.q2).toEqual({ source: "qa", confidence: 0.95 });
});

it("shows AI answer chip and per-question reason when AI reviews provide 理由/解析", async () => {
  const two = twoQuestionQuiz();
  const prepare = vi.fn(async (): Promise<QaPrepareResult> => ({
    answers: {},
    reviews: [],
    wrongOptions: {},
    stats: { taskGroups: 1, questionsLoaded: 2, matched: 0 },
  }));
  const solveAi = solveAiMock(async () => ({
    answers: { q1: ["a"] },
    reviews: [
      {
        questionId: "q1",
        answers: ["a"],
        probabilities: {},
        message: "AI 模型 (deepseek-r1) 判定推荐答案\n理由/解析：因为 2+2=4，所以选A。",
      },
    ],
  }));
  render(
    <QuizPanel
      quiz={two}
      active={false}
      dryRun={false}
      weight={20}
      onPrepareQa={prepare}
      onSolveAi={solveAi}
      onSnapshot={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "AI 答题" }));

  await waitFor(() => {
    expect(
      screen.getByText(/因为 2\+2=4，所以选A。|理由\/解析：因为 2\+2=4，所以选A。/),
    ).toBeInTheDocument();
  });
  expect(document.querySelector('.md-chip[data-color="accent"]')).toBeInTheDocument();
  expect(screen.getAllByText("AI 答题").length).toBeGreaterThan(1);
});

it("classifies an AI review without 理由/解析 as AI, not QA", () => {
  expect(
    sourceFromReview({
      questionId: "q1",
      answers: ["a"],
      probabilities: {},
      message: "AI 模型 (x) 判定推荐答案",
    }),
  ).toEqual({ source: "ai" });
  // 题库/已确认答案消息仍必须归类为题库。
  expect(
    sourceFromReview({
      questionId: "q1",
      answers: ["a"],
      probabilities: {},
      message: "题库命中标准答案",
    }),
  ).toEqual({ source: "qa" });
});

// --- Task 4: 官网同步按优先级合并 ---

it("ranks answer sources by user priority", () => {
  expect(answerSourceRank({ source: "user-unlocked" })).toBe(5);
  expect(answerSourceRank({ source: "qa", locked: true })).toBe(4);
  expect(answerSourceRank({ source: "user" })).toBe(3);
  expect(answerSourceRank({ source: "ai" })).toBe(2);
  expect(answerSourceRank({ source: "qa" })).toBe(1);
  expect(answerSourceRank({ source: "qa", confidence: 0.8 })).toBe(1);
  expect(answerSourceRank(undefined)).toBe(0);
});

it("merges incoming answers only when the local answer is empty or lower priority", () => {
  const questions = quiz().questions;
  const cases: Array<{
    name: string;
    local?: string[];
    localSource?: { source: "user" | "qa" | "ai" | "user-unlocked"; locked?: boolean };
    incoming: string[];
    incomingSource?: { source: "user" | "qa" | "ai" | "user-unlocked"; locked?: boolean };
    expected: string[] | undefined;
  }> = [
    { name: "local empty accepts incoming", incoming: ["a"], expected: ["a"] },
    {
      name: "user-unlocked beats qa-locked",
      local: ["b"],
      localSource: { source: "user-unlocked" },
      incoming: ["a"],
      incomingSource: { source: "qa", locked: true },
      expected: ["b"],
    },
    {
      name: "qa-locked beats user",
      local: ["b"],
      localSource: { source: "user" },
      incoming: ["a"],
      incomingSource: { source: "qa", locked: true },
      expected: ["a"],
    },
    {
      name: "user beats ai",
      local: ["b"],
      localSource: { source: "user" },
      incoming: ["a"],
      incomingSource: { source: "ai" },
      expected: ["b"],
    },
    {
      name: "ai beats qa fuzzy",
      local: ["b"],
      localSource: { source: "ai" },
      incoming: ["a"],
      incomingSource: { source: "qa" },
      expected: ["b"],
    },
    {
      name: "tie keeps local",
      local: ["b"],
      localSource: { source: "qa" },
      incoming: ["a"],
      incomingSource: { source: "qa" },
      expected: ["b"],
    },
    {
      // 官网直接同步的答案即使没有 review 也应按题库权威(qa)处理，
      // 不能输给本地 AI 答案。
      name: "official answer without review overrides local ai",
      local: ["b"],
      localSource: { source: "ai" },
      incoming: ["a"],
      expected: ["a"],
    },
    {
      name: "official answer without review loses to local user",
      local: ["b"],
      localSource: { source: "user" },
      incoming: ["a"],
      expected: ["b"],
    },
  ];
  for (const c of cases) {
    const localAnswers: QuizAnswers = c.local ? { q1: c.local } : {};
    const localSources: AnswerSourceMap = c.localSource ? { q1: c.localSource } : {};
    const incomingAnswers = { q1: c.incoming };
    const incomingSources: AnswerSourceMap = c.incomingSource ? { q1: c.incomingSource } : {};
    const merged = mergeAnswersByPriority(
      localAnswers,
      localSources,
      incomingAnswers,
      incomingSources,
      questions,
    );
    expect(merged.answers.q1, c.name).toEqual(c.expected);
  }
});

it("normalizes answers to valid option ids and preserves inputs when merging", () => {
  const questions = quiz().questions;
  const localAnswers = { q1: ["4"] }; // matches option text "4" -> id "a"
  const incomingAnswers = { q1: ["missing"] };
  const localSources = { q1: { source: "ai" as const } };
  const incomingSources = { q1: { source: "qa" as const } };
  const merged = mergeAnswersByPriority(
    localAnswers,
    localSources,
    incomingAnswers,
    incomingSources,
    questions,
  );
  expect(merged.answers.q1).toEqual(["a"]);
  expect(localAnswers).toEqual({ q1: ["4"] });
  expect(incomingAnswers).toEqual({ q1: ["missing"] });

  const empty = mergeAnswersByPriority({}, {}, { q1: ["invalid"] }, {}, questions);
  expect(empty.answers.q1).toBeUndefined();
});

// --- Task C2: 优先级 / 锁定 / 解锁 ---

function prepareWithMatches(
  matches: Record<string, { locked: boolean; confidence: number; exact: boolean }>,
): (questions: unknown, onProgress: (p: QaPrepareProgress) => void) => Promise<QaPrepareResult> {
  return async () => ({
    answers: { q1: ["b"] },
    reviews: [
      {
        questionId: "q1",
        answers: ["b"],
        probabilities: {},
        message: "题库单题ID精确命中 (来自本地题库)",
      },
    ],
    wrongOptions: {},
    stats: { taskGroups: 1, questionsLoaded: 2, matched: 1 },
    matches,
  });
}

it("locks exactly matched questions after 匹配题库 and allows unlocking", async () => {
  const two = twoQuestionQuiz();
  const cacheKey = getQuizCacheKey(two.accountId, two.cid, two.taskId, two.resourceId);
  render(
    <QuizPanel
      quiz={two}
      active={false}
      dryRun={false}
      weight={20}
      onPrepareQa={prepareWithMatches({ q1: { locked: true, confidence: 1, exact: true } })}
      onSnapshot={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "匹配题库" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "解锁" })).toBeInTheDocument());
  expect(screen.getByRole("radio", { name: "4" })).toBeDisabled();
  expect(loadQuizSources(getQuizSourcesKey(cacheKey)).q1).toEqual({
    source: "qa",
    exact: true,
    confidence: 1,
    locked: true,
  });

  fireEvent.click(screen.getByRole("button", { name: "解锁" }));
  await waitFor(() => expect(screen.queryByRole("button", { name: "解锁" })).toBeNull());
  expect(screen.getByRole("radio", { name: "4" })).toBeEnabled();
  expect(loadQuizSources(getQuizSourcesKey(cacheKey)).q1).toEqual({
    source: "user-unlocked",
    locked: false,
  });
});

it("keeps a user-unlocked source when syncing official paper data", async () => {
  const two = twoQuestionQuiz();
  const cacheKey = getQuizCacheKey(two.accountId, two.cid, two.taskId, two.resourceId);
  const synced: QuizState = {
    ...two,
    revision: 9,
    answers: { q1: ["a"] },
    reviews: [
      {
        questionId: "q1",
        answers: ["a"],
        probabilities: {},
        message: "题库命中标准答案",
      },
    ],
  };
  // 本地用户解锁的答案为 b；官网同步回来的题库答案为 a，不应覆盖。
  localStorage.setItem(cacheKey, JSON.stringify({ q1: ["b"] }));
  localStorage.setItem(
    getQuizSourcesKey(cacheKey),
    JSON.stringify({ q1: { source: "user-unlocked", locked: false } }),
  );
  vi.mocked(invoke).mockResolvedValue(response(synced));
  render(<QuizPanel quiz={two} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />);

  fireEvent.click(screen.getByRole("button", { name: "在官网打开试卷" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("open_uooc_quiz_portal", { cid: "42" }));
  fireEvent.click(screen.getByRole("button", { name: "同步官网试卷数据" }));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("control_uooc_quiz", {
      cid: "42",
      revision: 7,
      action: "check",
    }),
  );
  await waitFor(() =>
    expect(loadQuizSources(getQuizSourcesKey(cacheKey)).q1).toEqual({
      source: "user-unlocked",
      locked: false,
    }),
  );
  // 同步后缓存里的答案值仍然是本地用户解锁的 b，而不是官网的 a。
  expect(loadQuizCache(cacheKey)).toEqual({ q1: ["b"] });
  expect(screen.getByRole("radio", { name: "5" })).toBeChecked();
  expect(screen.queryByRole("button", { name: "解锁" })).toBeNull();
});

it("does not lock fuzzy QA matches", async () => {
  const two = twoQuestionQuiz();
  render(
    <QuizPanel
      quiz={two}
      active={false}
      dryRun={false}
      weight={20}
      onPrepareQa={prepareWithMatches({ q1: { locked: false, confidence: 0.8, exact: false } })}
      onSnapshot={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "匹配题库" }));
  await waitFor(() =>
    expect(
      loadQuizSources(
        getQuizSourcesKey(getQuizCacheKey(two.accountId, two.cid, two.taskId, two.resourceId)),
      ).q1,
    ).toBeDefined(),
  );
  expect(screen.queryByRole("button", { name: "解锁" })).toBeNull();
  expect(screen.getByRole("radio", { name: "4" })).toBeEnabled();
});

it("does not re-lock a user-unlocked question without an answer during AI matching", async () => {
  const two = twoQuestionQuiz();
  const cacheKey = getQuizCacheKey(two.accountId, two.cid, two.taskId, two.resourceId);
  localStorage.setItem(
    getQuizSourcesKey(cacheKey),
    JSON.stringify({ q1: { source: "user-unlocked", locked: false } }),
  );
  const solveAi = solveAiMock(async () => ({ answers: {}, reviews: [] }));
  render(
    <QuizPanel
      quiz={two}
      active={false}
      dryRun={false}
      weight={20}
      onPrepareQa={prepareWithMatches({ q1: { locked: true, confidence: 1, exact: true } })}
      onSolveAi={solveAi}
      onSnapshot={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "AI 答题" }));
  await waitFor(() => expect(solveAi).toHaveBeenCalled());
  expect(solveAi.mock.calls[0][0].map((q: { id: string }) => q.id)).toContain("q1");
  expect(loadQuizSources(getQuizSourcesKey(cacheKey)).q1).toEqual({
    source: "user-unlocked",
    locked: false,
  });
  expect(screen.queryByRole("button", { name: "解锁" })).toBeNull();
});

it("skips user-unlocked questions that already have an answer", async () => {
  const two = twoQuestionQuiz();
  const cacheKey = getQuizCacheKey(two.accountId, two.cid, two.taskId, two.resourceId);
  localStorage.setItem(
    getQuizSourcesKey(cacheKey),
    JSON.stringify({ q1: { source: "user-unlocked", locked: false } }),
  );
  // q1 has an answer in the cached quiz answers; the user made it before unlocking.
  const q = { ...two, answers: { q1: ["b"] } };
  const solveAi = solveAiMock(async () => ({ answers: {}, reviews: [] }));
  render(
    <QuizPanel
      quiz={q}
      active={false}
      dryRun={false}
      weight={20}
      onPrepareQa={async () => ({
        answers: {},
        reviews: [],
        wrongOptions: {},
        stats: { taskGroups: 1, questionsLoaded: 2, matched: 0 },
      })}
      onSolveAi={solveAi}
      onSnapshot={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "AI 答题" }));
  await waitFor(() => expect(solveAi).toHaveBeenCalled());
  expect(solveAi.mock.calls[0][0].map((item: { id: string }) => item.id)).not.toContain("q1");
});

it("does not claim QA confirmation when all questions were already answered by AI", async () => {
  const two = twoQuestionQuiz();
  const cacheKey = getQuizCacheKey(two.accountId, two.cid, two.taskId, two.resourceId);
  localStorage.setItem(
    getQuizSourcesKey(cacheKey),
    JSON.stringify({
      q1: { source: "ai", reason: "AI 模型 (x) 判定推荐答案" },
      q2: { source: "ai", reason: "AI 模型 (x) 判定推荐答案" },
    }),
  );
  localStorage.setItem(
    getQuizCacheKey(two.accountId, two.cid, two.taskId, two.resourceId),
    JSON.stringify({ q1: ["b"], q2: ["b"] }),
  );
  vi.mocked(invoke).mockImplementation(async (name) =>
    name === "save_uooc_quiz_answers" ? undefined : undefined,
  );
  const solveAi = solveAiMock(async () => ({ answers: {}, reviews: [] }));
  render(
    <QuizPanel
      quiz={two}
      active={false}
      dryRun={false}
      weight={20}
      onPrepareQa={async () => ({
        answers: {},
        reviews: [],
        wrongOptions: {},
        stats: { taskGroups: 1, questionsLoaded: 2, matched: 0 },
      })}
      onSolveAi={solveAi}
      onSnapshot={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "AI 答题" }));
  await waitFor(() =>
    expect(screen.getAllByText(/已由用户或 AI 完成作答/).length).toBeGreaterThan(0),
  );
  expect(screen.queryByText(/全部题目已在题库中命中确认答案/)).not.toBeInTheDocument();
  expect(solveAi).not.toHaveBeenCalled();
});

it("skips user-answered questions when selecting AI questions", async () => {
  const two = twoQuestionQuiz();
  const cacheKey = getQuizCacheKey(two.accountId, two.cid, two.taskId, two.resourceId);
  localStorage.setItem(getQuizSourcesKey(cacheKey), JSON.stringify({ q2: { source: "user" } }));
  const solveAi = solveAiMock(async () => ({ answers: {}, reviews: [] }));
  render(
    <QuizPanel
      quiz={two}
      active={false}
      dryRun={false}
      weight={20}
      onPrepareQa={async () => ({
        answers: {},
        reviews: [],
        wrongOptions: {},
        stats: { taskGroups: 1, questionsLoaded: 2, matched: 0 },
      })}
      onSolveAi={solveAi}
      onSnapshot={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "AI 答题" }));
  await waitFor(() => expect(solveAi).toHaveBeenCalled());
  expect(solveAi.mock.calls[0][0].map((q: { id: string }) => q.id)).not.toContain("q2");
  expect(solveAi.mock.calls[0][0].map((q: { id: string }) => q.id)).toContain("q1");
});

it("sends fuzzy QA matched questions to AI with supporting evidence retained", async () => {
  const two = twoQuestionQuiz();
  const prepare = vi.fn(async (): Promise<QaPrepareResult> => ({
    answers: {},
    reviews: [
      {
        questionId: "q1",
        answers: [],
        probabilities: {},
        message: "测验相似考点参考 (相似度 80%)",
      },
    ],
    wrongOptions: {},
    stats: { taskGroups: 1, questionsLoaded: 2, matched: 0 },
    matches: {
      q1: {
        locked: false,
        confidence: 0.8,
        exact: false,
        supportingAnswers: ["A"],
        referenceStem: "2+2?",
      },
    },
  }));
  const solveAi = solveAiMock(async () => ({ answers: {}, reviews: [] }));
  render(
    <QuizPanel
      quiz={two}
      active={false}
      dryRun={false}
      weight={20}
      onPrepareQa={prepare}
      onSolveAi={solveAi}
      onSnapshot={vi.fn()}
    />,
  );
  fireEvent.click(screen.getByRole("button", { name: "AI 答题" }));
  await waitFor(() => expect(solveAi).toHaveBeenCalled());
  expect(solveAi.mock.calls[0][0].map((q: { id: string }) => q.id)).toContain("q1");
  expect(solveAi.mock.calls[0][2]).toEqual({});
});

it("shows official correct/wrong diffs read-only on a passed quiz without changing the selected answer", async () => {
  const passed: QuizState = {
    ...quiz(),
    stage: "passed",
    answers: { q1: ["b"] },
    studentAnswers: { q1: ["b"] },
    correctAnswers: { q1: ["a"] },
    wrongAnswers: { q1: ["b"] },
    reviews: [],
  };
  vi.mocked(invoke).mockImplementation((cmd: string) => {
    if (cmd === "get_uooc_qa_reviews_for_questions") {
      return Promise.resolve([
        {},
        [{ questionId: "q1", answers: ["a"], probabilities: {}, message: "题库标准答案" }],
        {},
      ]);
    }
    return Promise.resolve();
  });

  render(
    <QuizPanel quiz={passed} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />,
  );

  await waitFor(() => {
    expect(invoke).toHaveBeenCalledWith("get_uooc_qa_reviews_for_questions", {
      questions: passed.questions,
    });
  });
  expect(screen.getByText("标准答案")).toBeInTheDocument();
  expect(screen.getByText("排除答案")).toBeInTheDocument();
  expect(screen.getByRole("radio", { name: /5/ })).toBeChecked();
  expect(screen.getByRole("radio", { name: /4/ })).not.toBeChecked();
});

it("marks standard and excluded options directly on a passed single-choice paper", () => {
  const passed: QuizState = {
    ...twoQuestionQuiz(),
    stage: "passed",
    answers: { q1: ["b"], q2: ["a"] },
    studentAnswers: { q1: ["b"], q2: ["a"] },
    correctAnswers: { q1: ["a"] },
    // 官网只公布了正确答案；用户错选的 B 由逐题判分结果推出并标记为排除。
    questionResults: {
      q1: { correct: false, earned: 0, total: 1.5 },
      q2: { correct: true, earned: 1.5, total: 1.5 },
    },
    reviews: [],
  };
  vi.mocked(invoke).mockResolvedValue(undefined);

  render(
    <QuizPanel quiz={passed} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />,
  );

  // 标准答案/排除答案直接标注在对应选项上，而不是题目下方的整体徽标。
  expect(screen.getByText("标准答案")).toBeInTheDocument();
  expect(screen.getByText("排除答案")).toBeInTheDocument();
  // 单选选项仍是可访问的 radio，且保留用户提交时的选择。
  const chosen = screen.getByRole("radio", { name: /5/ });
  expect(chosen).toBeChecked();
  expect(chosen).toBeDisabled();
});

it("falls back to the QA bank to mark the correct option when official answers are hidden", async () => {
  const passed: QuizState = {
    ...quiz(),
    stage: "passed",
    answers: { q1: ["b"] },
    studentAnswers: { q1: ["b"] },
    reviews: [],
  };
  vi.mocked(invoke).mockImplementation((cmd: string) => {
    if (cmd === "get_uooc_qa_reviews_for_questions") {
      return Promise.resolve([
        {},
        [{ questionId: "q1", answers: ["a"], probabilities: {}, message: "题库标准答案" }],
        {},
      ]);
    }
    return Promise.resolve();
  });

  render(
    <QuizPanel quiz={passed} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />,
  );

  await waitFor(() => {
    expect(screen.getByText("标准答案")).toBeInTheDocument();
  });
});

it("shows per-question correct/wrong verdicts from official grading on a passed paper", () => {
  const passed: QuizState = {
    ...twoQuestionQuiz(),
    stage: "passed",
    answers: { q1: ["b"], q2: ["a"] },
    studentAnswers: { q1: ["b"], q2: ["a"] },
    reviews: [],
    questionResults: {
      q1: { correct: true, earned: 1.5, total: 1.5 },
      q2: { correct: false, earned: 0, total: 1.5 },
    },
  };
  vi.mocked(invoke).mockResolvedValue(undefined);

  render(
    <QuizPanel quiz={passed} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />,
  );

  expect(screen.getByText("正确")).toBeInTheDocument();
  expect(screen.getByText("错误")).toBeInTheDocument();
});

it("renders partial credit verdict distinctly from wrong", () => {
  const passed: QuizState = {
    ...quiz(),
    stage: "passed",
    answers: { q1: ["a"] },
    studentAnswers: { q1: ["a"] },
    reviews: [],
    questionResults: { q1: { correct: false, earned: 1, total: 2 } },
  };
  vi.mocked(invoke).mockResolvedValue(undefined);

  render(
    <QuizPanel quiz={passed} active={false} dryRun={false} weight={20} onSnapshot={vi.fn()} />,
  );

  expect(screen.getByText("部分得分 1/2")).toBeInTheDocument();
  expect(screen.queryByText("错误")).not.toBeInTheDocument();
});

it("hides the unlock action and disables submit on a passed exam paper", async () => {
  const passed: QuizState = {
    ...quiz(),
    stage: "passed",
    answers: { q1: ["b"] },
  };
  const cacheKey = getQuizCacheKey("7", "42", "99", "21");
  localStorage.setItem(
    getQuizSourcesKey(cacheKey),
    JSON.stringify({ q1: { source: "qa", locked: true } }),
  );
  vi.mocked(invoke).mockResolvedValue(undefined);

  render(
    <QuizPanel
      quiz={passed}
      active={false}
      dryRun={false}
      isExam
      limitTime={10}
      weight={20}
      onSnapshot={vi.fn()}
    />,
  );

  await waitFor(() => {
    expect(screen.getByText("已完成")).toBeInTheDocument();
  });
  expect(screen.queryByRole("button", { name: "解锁" })).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: "提交试卷" })).toBeDisabled();
  expect(screen.queryByText(/剩余时间:/)).not.toBeInTheDocument();
});

it("watches portal submission and syncs the completed course quiz", async () => {
  vi.mocked(invoke).mockImplementation((cmd: string) => {
    if (cmd === "open_uooc_quiz_portal") return Promise.resolve();
    if (cmd === "uooc_paper_submitted") return Promise.resolve(true);
    if (cmd === "control_uooc_quiz") return Promise.resolve(response(quiz()));
    if (cmd === "fetch_uooc_completed_quiz") return Promise.resolve(response(quiz()));
    return Promise.resolve();
  });
  const onSnapshot = vi.fn();
  render(
    <QuizPanel quiz={quiz()} active={false} dryRun={false} weight={20} onSnapshot={onSnapshot} />,
  );

  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "在官网打开试卷" }));
  });
  await waitFor(() => {
    expect(invoke).toHaveBeenCalledWith("open_uooc_quiz_portal", { cid: "42" });
  });

  await act(async () => {
    submissionHandlers[submissionHandlers.length - 1]?.({
      payload: { cid: "42", taskId: "99" },
    });
    await Promise.resolve();
  });
  await waitFor(() => {
    expect(invoke).toHaveBeenCalledWith("control_uooc_quiz", {
      cid: "42",
      revision: 7,
      action: "check",
    });
    expect(invoke).toHaveBeenCalledWith("fetch_uooc_completed_quiz", {
      cid: "42",
      taskId: "99",
    });
    expect(onSnapshot).toHaveBeenCalled();
  });
});

it("applies MCP buffer answers without overriding user-selected choices", async () => {
  const handlers: Array<(event: { payload: unknown }) => void> = [];
  vi.mocked(listen).mockImplementation(async (event, cb) => {
    if (event === "uooc-mcp-answer-buffer") handlers.push(cb as (e: { payload: unknown }) => void);
    return () => {};
  });
  vi.mocked(invoke).mockImplementation(async (cmd) => {
    if (cmd === "uooc_get_exam_answer_buffer") return [];
    if (cmd === "uooc_clear_exam_answer_buffer") return "已清空";
    return undefined;
  });
  const examQuiz: QuizState = {
    ...twoQuestionQuiz(),
    mode: "supervised",
    answers: {},
  };
  const cacheKey = getQuizCacheKey("7", "42", "99", "21");
  const sourcesKey = getQuizSourcesKey(cacheKey);
  saveQuizCache(cacheKey, { q1: ["a"] });
  saveQuizSources(sourcesKey, { q1: { source: "user" } });
  render(
    <QuizPanel
      quiz={examQuiz}
      active={true}
      dryRun={false}
      weight={20}
      onSnapshot={vi.fn()}
      onSolveAi={vi.fn()}
      onSaveDraft={vi.fn().mockResolvedValue(undefined)}
      isExam={true}
    />,
  );
  await waitFor(() => expect(handlers.length).toBeGreaterThan(0));
  await act(async () => {
    handlers[0]({
      payload: {
        cid: "42",
        taskId: "99",
        revision: 1,
        changes: [
          {
            questionId: "q1",
            answer: ["b"],
            review: { questionId: "q1", answers: ["b"], probabilities: {}, message: "MCP 理由" },
          },
          { questionId: "q2", answer: ["a"], review: null },
        ],
      },
    });
  });
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "应用 MCP 修改" }));
  });
  await waitFor(() => {
    expect(screen.getByText("应用 Agent 通过 MCP 提交的修改")).toBeInTheDocument();
  });
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "应用修改" }));
  });
  await waitFor(() => {
    expect(invoke).toHaveBeenCalledWith("uooc_clear_exam_answer_buffer", {
      cid: "42",
      taskId: "99",
    });
  });
  expect(loadQuizCache(cacheKey)).toEqual({ q1: ["a"], q2: ["a"] });
  expect(loadQuizSources(sourcesKey)?.q1?.source).toBe("user");
  expect(loadQuizSources(sourcesKey)?.q2?.source).toBe("ai");
});
