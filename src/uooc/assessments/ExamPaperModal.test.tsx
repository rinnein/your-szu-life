/** @vitest-environment jsdom */
import "@testing-library/jest-dom/vitest";
import { describe, expect, it, vi, beforeEach, afterEach } from "vite-plus/test";
import { render, screen, fireEvent, waitFor, act, cleanup } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { ExamPaperModal } from "./ExamPaperModal";
import { getQuizCacheKey, getQuizSourcesKey } from "../quiz/QuizPanel";
import type { ExamPaper, ExamTask } from "../state/types";
import type { QuizPanelProps } from "../quiz/QuizPanel";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
  Channel: class MockChannel {
    onmessage = null;
  },
}));
const { submissionHandlers } = vi.hoisted(() => ({
  submissionHandlers: [] as Array<(event: { payload: { cid: string; taskId: string } }) => void>,
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((_event: string, handler: (event: { payload: unknown }) => void) => {
    if (_event === "uooc-paper-submitted") {
      submissionHandlers.push(
        handler as (event: { payload: { cid: string; taskId: string } }) => void,
      );
    }
    return Promise.resolve(() => {});
  }),
}));

type PrepareQa = NonNullable<QuizPanelProps["onPrepareQa"]>;
const { prepareQaState } = vi.hoisted(() => ({
  prepareQaState: { current: undefined as PrepareQa | undefined },
}));
vi.mock("../quiz/QuizPanel", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../quiz/QuizPanel")>();
  return {
    ...actual,
    QuizPanel: (props: QuizPanelProps) => {
      prepareQaState.current = props.onPrepareQa;
      return <actual.QuizPanel {...props} />;
    },
  };
});
async function prepareCallback(): Promise<PrepareQa> {
  await waitFor(() => {
    expect(prepareQaState.current).toBeDefined();
  });
  return prepareQaState.current!;
}

afterEach(() => {
  cleanup();
  localStorage.clear();
});

const mockExam: ExamTask = {
  id: "e101",
  title: "计算机网络期末考试",
  cid: "c101",
  courseName: "计算机网络",
  startTime: "2026-10-01 09:00:00",
  endTime: "2026-10-31 18:00:00",
  limitTime: 90,
  status: 1,
  chance: 1,
  submitCount: 0,
  taskId: "t101",
};

const mockPaper: ExamPaper = {
  taskId: "t101",
  title: "计算机网络期末考试",
  cid: "c101",
  limitTime: 90,
  questions: [
    {
      id: "q1",
      text: "TCP 协议建立连接需要几次握手？",
      kind: "single",
      options: [
        { id: "A", text: "1次" },
        { id: "B", text: "2次" },
        { id: "C", text: "3次" },
        { id: "D", text: "4次" },
      ],
      blanks: 0,
      images: [],
    },
    {
      id: "q2",
      text: "下列属于传输层协议的有：",
      kind: "multiple",
      options: [
        { id: "A", text: "TCP" },
        { id: "B", text: "UDP" },
        { id: "C", text: "IP" },
      ],
      blanks: 0,
      images: [],
    },
    {
      id: "q3",
      text: "请简述三次握手的主要作用。",
      kind: "subjective",
      options: [],
      blanks: 0,
      images: [],
    },
  ],
  answers: {},
  reviews: [],
  isSubmitted: false,
};

describe("ExamPaperModal", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    submissionHandlers.length = 0;
    prepareQaState.current = undefined;
    localStorage.clear();
    Element.prototype.getAnimations = () => [];
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "get_uooc_exam_paper") {
        return Promise.resolve(mockPaper);
      }
      if (cmd === "save_uooc_exam_draft") {
        return Promise.resolve();
      }
      if (cmd === "submit_uooc_exam") {
        return Promise.resolve("试卷已成功提交");
      }
      if (cmd === "get_uooc_qa_reviews_for_questions") {
        return Promise.resolve([{}, [], {}]);
      }
      if (cmd === "match_uooc_paper_qa") {
        return Promise.resolve([
          { q1: ["C"] },
          [
            {
              questionId: "q1",
              answers: ["C"],
              probabilities: {},
              message: "题库单题精确命中 (标准答案)",
            },
          ],
        ]);
      }
      if (cmd === "prepare_uooc_paper_qa") {
        return Promise.resolve({
          answers: { q1: ["C"] },
          reviews: [
            {
              questionId: "q1",
              answers: ["C"],
              probabilities: {},
              message: "题库单题精确命中 (标准答案)",
            },
          ],
          wrongOptions: {},
          stats: { taskGroups: 1, questionsLoaded: 3, matched: 1 },
        });
      }
      if (cmd === "solve_uooc_paper_ai") {
        return Promise.resolve([
          { q2: ["A", "B"], q3: ["同步双方初始序列号，确认双方发送与接收正常"] },
          [
            {
              questionId: "q2",
              answers: ["A", "B"],
              probabilities: { A: 0.95, B: 0.95, C: 0.05 },
              message: "AI 判定建议选项: A, B",
            },
            {
              questionId: "q3",
              answers: ["同步双方初始序列号，确认双方发送与接收正常"],
              probabilities: {},
              message: "AI 理由: 建立可靠通信连接",
            },
          ],
        ]);
      }
      if (cmd === "generate_uooc_subjective") {
        return Promise.resolve("AI 生成简答草稿：三次握手确保全双工通道正常打开。");
      }
      return Promise.resolve();
    });
  });

  it("loads paper and displays questions with countdown and tags", async () => {
    render(<ExamPaperModal exam={mockExam} isOpen={true} onClose={vi.fn()} />);

    await waitFor(() => {
      expect(screen.getAllByText("计算机网络期末考试")[0]).toBeInTheDocument();
      expect(screen.getByText("TCP 协议建立连接需要几次握手？")).toBeInTheDocument();
      expect(screen.getByText("下列属于传输层协议的有：")).toBeInTheDocument();
      expect(screen.getByText("请简述三次握手的主要作用。")).toBeInTheDocument();
      expect(screen.getByText(/剩余时间: 90:00/)).toBeInTheDocument();
    });
  });

  it("executes matchQa with step session modal and updates standard answers", async () => {
    render(<ExamPaperModal exam={mockExam} isOpen={true} onClose={vi.fn()} />);

    await waitFor(() => {
      expect(screen.getByText("TCP 协议建立连接需要几次握手？")).toBeInTheDocument();
    });

    const matchBtn = screen.getByRole("button", { name: /匹配题库/ });
    await act(async () => {
      fireEvent.click(matchBtn);
    });

    // 验证弹出多步骤流程 Modal
    await waitFor(() => {
      expect(screen.getByText("题库匹配流程")).toBeInTheDocument();
      expect(screen.getByText("已提取试卷结构（共 3 道题目）")).toBeInTheDocument();
    });

    // 完成后点击确认并返回作答
    const confirmDoneBtn = screen.getByRole("button", { name: "确认并返回作答" });
    await act(async () => {
      fireEvent.click(confirmDoneBtn);
    });

    await waitFor(() => {
      expect(screen.queryByText("题库匹配流程")).not.toBeInTheDocument();
      expect(screen.getByText("题库单题精确命中 (标准答案)")).toBeInTheDocument();
    });
  });

  it("filters bank confirmed questions before requesting AI and merges answers safely", async () => {
    render(<ExamPaperModal exam={mockExam} isOpen={true} onClose={vi.fn()} />);

    await waitFor(() => {
      expect(screen.getByText("TCP 协议建立连接需要几次握手？")).toBeInTheDocument();
    });

    // 1. 先匹配题库命中 q1
    const matchBtn = screen.getByRole("button", { name: /匹配题库/ });
    await act(async () => {
      fireEvent.click(matchBtn);
    });
    const confirmDoneBtn = await screen.findByRole("button", { name: "确认并返回作答" });
    await act(async () => {
      fireEvent.click(confirmDoneBtn);
    });

    // 2. 再执行 AI 智能答题
    const aiBtn = screen.getByRole("button", { name: /AI 智能答题/ });
    await act(async () => {
      fireEvent.click(aiBtn);
    });

    await waitFor(() => {
      // 验证 solve_uooc_paper_ai 只向 AI 发送了未确认题库标准答案的题目（q2 和 q3，过滤掉了 q1）
      expect(invoke).toHaveBeenCalledWith("solve_uooc_paper_ai", {
        questions: expect.arrayContaining([
          expect.objectContaining({ id: "q2" }),
          expect.objectContaining({ id: "q3" }),
        ]),
        wrongOptions: {},
        onEvent: expect.any(Object),
        qaMatchEvidence: [],
      });
      // 检查 q1 不在发送给 AI 的问题列表中
      const calls = vi
        .mocked(invoke)
        .mock.calls.filter((c: unknown[]) => c[0] === "solve_uooc_paper_ai");
      expect(calls.length).toBe(1);
      const sentQuestions = (calls[0][1] as { questions: { id: string }[] }).questions;
      expect(sentQuestions.some((q) => q.id === "q1")).toBe(false);
    });

    const finishAiBtn = await screen.findByRole("button", { name: "确认并返回作答" });
    await act(async () => {
      fireEvent.click(finishAiBtn);
    });

    // 验证 q1 题库标准答案仍然存在，q2/q3 获得了 AI 推荐
    await waitFor(() => {
      expect(screen.getAllByText("题库单题精确命中 (标准答案)").length).toBeGreaterThan(0);
      expect(screen.getAllByText(/AI 理由: 建立可靠通信连接/).length).toBeGreaterThan(0);
    });
  });

  it("prepares the local bank before matchQa button and displays matched answers", async () => {
    const prepareResult = {
      answers: { q1: ["C"] },
      reviews: [
        {
          questionId: "q1",
          answers: ["C"],
          probabilities: {},
          message: "题库单题精确命中 (标准答案)",
        },
      ],
      wrongOptions: {},
      stats: { taskGroups: 1, questionsLoaded: 3, matched: 1 },
    };
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "get_uooc_exam_paper") return Promise.resolve(mockPaper);
      if (cmd === "prepare_uooc_paper_qa") return Promise.resolve(prepareResult);
      return Promise.resolve();
    });

    render(<ExamPaperModal exam={mockExam} isOpen={true} onClose={vi.fn()} />);
    await waitFor(() => {
      expect(screen.getByText("TCP 协议建立连接需要几次握手？")).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole("button", { name: /匹配题库/ }));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        "prepare_uooc_paper_qa",
        expect.objectContaining({
          cid: mockExam.cid,
          questions: expect.arrayContaining([expect.objectContaining({ id: "q1" })]),
          onProgress: expect.any(Object),
        }),
      );
    });
    const confirmDoneBtn = await screen.findByRole("button", { name: "确认并返回作答" });
    await act(async () => {
      fireEvent.click(confirmDoneBtn);
    });
    await waitFor(() => {
      expect(screen.getByText("题库单题精确命中 (标准答案)")).toBeInTheDocument();
    });
  });

  it("prepares bank before AI button and only sends unconfirmed questions", async () => {
    const prepareResult = {
      answers: { q1: ["C"] },
      reviews: [
        {
          questionId: "q1",
          answers: ["C"],
          probabilities: {},
          message: "题库单题精确命中 (标准答案)",
        },
      ],
      wrongOptions: {},
      stats: { taskGroups: 1, questionsLoaded: 3, matched: 1 },
    };
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "get_uooc_exam_paper") return Promise.resolve(mockPaper);
      if (cmd === "prepare_uooc_paper_qa") return Promise.resolve(prepareResult);
      if (cmd === "solve_uooc_paper_ai") {
        return Promise.resolve([{ q2: ["A", "B"] }, []]);
      }
      return Promise.resolve();
    });

    render(<ExamPaperModal exam={mockExam} isOpen={true} onClose={vi.fn()} />);
    await waitFor(() => {
      expect(screen.getByText("TCP 协议建立连接需要几次握手？")).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole("button", { name: /AI 智能答题/ }));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        "prepare_uooc_paper_qa",
        expect.objectContaining({ cid: mockExam.cid, onProgress: expect.any(Object) }),
      );
      const calls = vi
        .mocked(invoke)
        .mock.calls.filter((c: unknown[]) => c[0] === "solve_uooc_paper_ai");
      expect(calls.length).toBe(1);
      const sentQuestions = (calls[0][1] as { questions: { id: string }[] }).questions;
      expect(sentQuestions.map((q) => q.id)).toEqual(["q2", "q3"]);
      expect(sentQuestions.map((q) => q.id)).not.toContain("q1");
    });
  });

  it("passes an onPrepareQa callback wired to prepare_uooc_paper_qa with cid and questions", async () => {
    const result = {
      answers: { q1: ["C"] },
      reviews: [],
      wrongOptions: {},
      stats: { taskGroups: 1, questionsLoaded: 3, matched: 0 },
    };
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "get_uooc_exam_paper") return Promise.resolve(mockPaper);
      if (cmd === "prepare_uooc_paper_qa") return Promise.resolve(result);
      return Promise.resolve();
    });

    render(<ExamPaperModal exam={mockExam} isOpen={true} onClose={vi.fn()} />);

    const onPrepareQa = await prepareCallback();
    const onProgress = vi.fn();
    await expect(onPrepareQa(mockPaper.questions, onProgress)).resolves.toEqual(result);

    expect(invoke).toHaveBeenCalledWith(
      "prepare_uooc_paper_qa",
      expect.objectContaining({
        cid: mockExam.cid,
        questions: expect.arrayContaining([expect.objectContaining({ id: "q1" })]),
        onProgress: expect.any(Object),
      }),
    );
  });

  it("handles subjective question AI answer generation", async () => {
    render(<ExamPaperModal exam={mockExam} isOpen={true} onClose={vi.fn()} />);

    await waitFor(() => {
      expect(screen.getByText("请简述三次握手的主要作用。")).toBeInTheDocument();
    });

    const aiSubBtn = screen.getByRole("button", { name: /AI 解答/ });
    await act(async () => {
      fireEvent.click(aiSubBtn);
    });

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("generate_uooc_subjective", {
        stem: "请简述三次握手的主要作用。",
        question: expect.objectContaining({ id: "q3", text: "请简述三次握手的主要作用。" }),
        context: null,
        referenceExamples: null,
      });
      expect(
        screen.getByDisplayValue("AI 生成简答草稿：三次握手确保全双工通道正常打开。"),
      ).toBeInTheDocument();
    });
  });

  it("merges synced official answers by source priority without clearing the local cache", async () => {
    const cacheKey = getQuizCacheKey(mockExam.cid, mockExam.cid, mockExam.taskId, mockExam.taskId);
    localStorage.setItem(cacheKey, JSON.stringify({ q1: ["B"], q3: ["本地答案"] }));
    localStorage.setItem(
      getQuizSourcesKey(cacheKey),
      JSON.stringify({ q1: { source: "user" }, q3: { source: "user" } }),
    );
    const synced: ExamPaper = {
      ...mockPaper,
      answers: { q1: ["C"], q2: ["A"] },
    };
    let calls = 0;
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "get_uooc_exam_paper") {
        calls += 1;
        return Promise.resolve(synced);
      }
      return Promise.resolve();
    });

    render(<ExamPaperModal exam={mockExam} isOpen={true} onClose={vi.fn()} />);
    await waitFor(() => {
      expect(screen.getByText("TCP 协议建立连接需要几次握手？")).toBeInTheDocument();
    });
    // 用户手选答案优先：q1 显示本地 B，q3 保留本地答案；官网同步填补本地为空的 q2。
    expect(screen.getByRole("radio", { name: "2次" })).toBeChecked();
    expect(screen.getByRole("checkbox", { name: "TCP" })).toBeChecked();
    expect(screen.getByDisplayValue("本地答案")).toBeInTheDocument();

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "同步官网" }));
    });
    await waitFor(() => expect(calls).toBe(2));
    expect(
      vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === "get_uooc_exam_paper"),
    ).toHaveLength(2);
    expect(screen.getByRole("radio", { name: "2次" })).toBeChecked();
    expect(screen.getByRole("checkbox", { name: "TCP" })).toBeChecked();
    expect(screen.getByDisplayValue("本地答案")).toBeInTheDocument();
    expect(localStorage.getItem(cacheKey)).toBe(JSON.stringify({ q1: ["B"], q3: ["本地答案"] }));
  });

  it("allows clicking 在官网打开试卷 even when paper is already submitted (passed stage)", async () => {
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "get_uooc_exam_paper") {
        return Promise.resolve({ ...mockPaper, isSubmitted: true });
      }
      return Promise.resolve();
    });

    render(<ExamPaperModal exam={mockExam} isOpen={true} onClose={vi.fn()} />);

    await waitFor(() => {
      expect(screen.getByText("已完成")).toBeInTheDocument();
    });

    const portalBtn = screen.getByRole("button", { name: "在官网打开试卷" });
    expect(portalBtn).toBeEnabled();
    await act(async () => {
      fireEvent.click(portalBtn);
    });

    expect(invoke).toHaveBeenCalledWith("open_uooc_task_portal", { taskId: "t101" });
  });

  it("handles 601 course evaluation validation error with guidance alert and portal open", async () => {
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "get_uooc_exam_paper") return Promise.resolve(mockPaper);
      if (cmd === "submit_uooc_exam") {
        return Promise.reject(
          "请先完成课程评价：必须先完成课程教学评价方可提交试卷（UOOC 业务码 601）。可在官网打开课程完成评价后再提交。",
        );
      }
      return Promise.resolve();
    });

    render(<ExamPaperModal exam={mockExam} isOpen={true} onClose={vi.fn()} />);

    await waitFor(() => {
      expect(screen.getByText("TCP 协议建立连接需要几次握手？")).toBeInTheDocument();
    });

    // 点击交卷
    const submitBtn = screen.getByRole("button", { name: "提交试卷" });
    await act(async () => {
      fireEvent.click(submitBtn);
    });

    // 确认交卷
    const confirmBtn = await screen.findByRole("button", { name: "确认提交" });
    await act(async () => {
      fireEvent.click(confirmBtn);
    });

    // 验证弹出 601 课程评价警告横幅与前往官网按钮
    await waitFor(() => {
      expect(screen.getByText("提示：需要先完成课程教学评价")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "前往官网完成评价" })).toBeInTheDocument();
    });

    // 点击前往官网完成评价
    const toPortalBtn = screen.getByRole("button", { name: "前往官网完成评价" });
    await act(async () => {
      fireEvent.click(toPortalBtn);
    });

    expect(invoke).toHaveBeenCalledWith("open_uooc_task_portal", { taskId: "t101" });
  });

  it("treats AFS 601 as captcha (not course evaluation) and shows the captcha dialog", async () => {
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "get_uooc_exam_paper") return Promise.resolve(mockPaper);
      if (cmd === "submit_uooc_exam") {
        return Promise.reject(
          "提交试卷失败: UOOC 要求人机验证（AFS）：请在官网完成验证码后重试（业务码 601）：The Afs SessionId field is required",
        );
      }
      return Promise.resolve();
    });

    render(<ExamPaperModal exam={mockExam} isOpen={true} onClose={vi.fn()} />);

    await waitFor(() => {
      expect(screen.getByText("TCP 协议建立连接需要几次握手？")).toBeInTheDocument();
    });

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "提交试卷" }));
    });
    await act(async () => {
      fireEvent.click(await screen.findByRole("button", { name: "确认提交" }));
    });

    await waitFor(() => {
      expect(screen.getByRole("alertdialog", { name: "需要人机验证" })).toBeInTheDocument();
    });
    expect(screen.queryByText("提示：需要先完成课程教学评价")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "前往官网完成评价" })).not.toBeInTheDocument();
  });

  it("shows captcha guidance dialog on 110/107 and opens the official task portal", async () => {
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "get_uooc_exam_paper") return Promise.resolve(mockPaper);
      if (cmd === "submit_uooc_exam") {
        return Promise.reject("提交试卷失败: UOOC 要求人机验证：请完成智能验证（业务码 110）");
      }
      return Promise.resolve();
    });

    render(<ExamPaperModal exam={mockExam} isOpen={true} onClose={vi.fn()} />);

    await waitFor(() => {
      expect(screen.getByText("TCP 协议建立连接需要几次握手？")).toBeInTheDocument();
    });

    const submitBtn = screen.getByRole("button", { name: "提交试卷" });
    await act(async () => {
      fireEvent.click(submitBtn);
    });
    const confirmBtn = await screen.findByRole("button", { name: "确认提交" });
    await act(async () => {
      fireEvent.click(confirmBtn);
    });

    await waitFor(() => {
      expect(screen.getByText("需要人机验证")).toBeInTheDocument();
      expect(
        screen.getByText(/请在打开的官网页面完成验证码并提交试卷；答案可能已暂存，具体以官网为准/),
      ).toBeInTheDocument();
      expect(screen.queryByText(/答案已自动暂存到官网。/)).not.toBeInTheDocument();
    });

    const portalBtn = screen.getByRole("button", { name: "前往官网完成验证并提交" });
    await act(async () => {
      fireEvent.click(portalBtn);
    });
    expect(invoke).toHaveBeenCalledWith("open_uooc_task_portal", { taskId: "t101" });
    await waitFor(() => {
      expect(screen.queryByText("需要人机验证")).not.toBeInTheDocument();
    });
  });

  it("keeps captcha guidance blocking: dialog-no-close, no onClose-driven dismissal", async () => {
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "get_uooc_exam_paper") return Promise.resolve(mockPaper);
      if (cmd === "submit_uooc_exam") {
        return Promise.reject("提交试卷失败: UOOC 要求人机验证：请完成智能验证（业务码 110）");
      }
      return Promise.resolve();
    });

    render(<ExamPaperModal exam={mockExam} isOpen={true} onClose={vi.fn()} />);
    await waitFor(() => {
      expect(screen.getByText("TCP 协议建立连接需要几次握手？")).toBeInTheDocument();
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "提交试卷" }));
    });
    await act(async () => {
      fireEvent.click(await screen.findByRole("button", { name: "确认提交" }));
    });
    const guidance = await screen.findByRole("alertdialog", { name: "需要人机验证" });
    // The blocking guidance must opt out of the globally enabled close button.
    expect(guidance).toHaveClass("dialog-no-close");
    // 无 onClose：Escape / 全局关闭按钮回调都不应消散这块阻塞指引。
    await act(async () => {
      fireEvent.keyDown(guidance, { key: "Escape", keyCode: 27 });
    });
    expect(screen.getByRole("alertdialog", { name: "需要人机验证" })).toBeInTheDocument();
    // 两个明确的收尾按钮仍然可用。
    expect(screen.getByRole("button", { name: "我已在官网完成" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "前往官网完成验证并提交" })).toBeInTheDocument();
  });

  it("keeps submitted answers and shows official answer diffs for a submitted paper", async () => {
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "get_uooc_exam_paper") {
        return Promise.resolve({
          ...mockPaper,
          isSubmitted: true,
          answers: {},
          correctAnswers: { q1: ["C"] },
          wrongAnswers: { q1: ["B"] },
          reviews: [],
        });
      }
      if (cmd === "get_uooc_qa_reviews_for_questions") {
        return Promise.resolve([
          {},
          [{ questionId: "q1", answers: ["C"], probabilities: {}, message: "题库标准答案" }],
          {},
        ]);
      }
      return Promise.resolve();
    });
    const cacheKey = getQuizCacheKey("c101", "c101", "t101", "t101");
    localStorage.setItem(cacheKey, JSON.stringify({ q1: ["B"] }));

    render(<ExamPaperModal exam={mockExam} isOpen={true} onClose={vi.fn()} />);

    await waitFor(() => {
      expect(screen.getByText("已完成")).toBeInTheDocument();
      expect(screen.getByText("标准答案")).toBeInTheDocument();
    });
    // 用户实际提交的选项仍显示为「已选」，即使官网标准答案是 C。
    expect(screen.getByRole("radio", { name: "2次" })).toBeChecked();
    expect(screen.getByText("排除答案")).toBeInTheDocument();
    // 只读展示不得覆盖本地缓存中的用户作答。
    expect(localStorage.getItem(cacheKey)).toBe(JSON.stringify({ q1: ["B"] }));
  });

  it("reloads paper and closes the captcha alert when the submission watcher fires", async () => {
    vi.mocked(invoke).mockImplementation((cmd: string) => {
      if (cmd === "get_uooc_exam_paper") return Promise.resolve(mockPaper);
      if (cmd === "submit_uooc_exam") {
        return Promise.reject("提交试卷失败: UOOC 要求人机验证（业务码 110）");
      }
      if (cmd === "get_uooc_qa_reviews_for_questions") {
        return Promise.resolve([{}, [], {}]);
      }
      return Promise.resolve();
    });
    const onSubmitted = vi.fn();
    render(
      <ExamPaperModal exam={mockExam} isOpen={true} onClose={vi.fn()} onSubmitted={onSubmitted} />,
    );

    await waitFor(() => {
      expect(screen.getByText("TCP 协议建立连接需要几次握手？")).toBeInTheDocument();
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "提交试卷" }));
    });
    await act(async () => {
      fireEvent.click(await screen.findByRole("button", { name: "确认提交" }));
    });
    await screen.findByRole("alertdialog", { name: "需要人机验证" });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "前往官网完成验证并提交" }));
    });
    const paperCallsBefore = vi
      .mocked(invoke)
      .mock.calls.filter((c: unknown[]) => c[0] === "get_uooc_exam_paper").length;
    expect(paperCallsBefore).toBeGreaterThan(0);

    await act(async () => {
      submissionHandlers[submissionHandlers.length - 1]?.({
        payload: { cid: "c101", taskId: "t101" },
      });
      await Promise.resolve();
    });

    await waitFor(() => {
      expect(screen.queryByRole("alertdialog", { name: "需要人机验证" })).not.toBeInTheDocument();
      expect(onSubmitted).toHaveBeenCalledTimes(1);
      const paperCalls = vi
        .mocked(invoke)
        .mock.calls.filter((c: unknown[]) => c[0] === "get_uooc_exam_paper").length;
      expect(paperCalls).toBeGreaterThan(paperCallsBefore);
    });
  });

  it("shares only the user's own answers from a submitted paper", async () => {
    vi.mocked(invoke).mockImplementation(async (cmd) => {
      if (cmd === "get_uooc_exam_paper")
        return { ...mockPaper, isSubmitted: true, answers: { q1: ["C"] } };
      if (cmd === "share_uooc_own_answers") return "https://uooc.rinne.in/share/abc123";
      return undefined;
    });
    render(<ExamPaperModal exam={mockExam} isOpen={true} onClose={() => {}} />);
    fireEvent.click(await screen.findByRole("button", { name: "分享我的作答" }));
    expect(await screen.findByText(/仅打包并分享你本人作答/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "确认分享" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("share_uooc_own_answers", {
        cid: "c101",
        taskId: "t101",
      }),
    );
    expect(await screen.findByText("https://uooc.rinne.in/share/abc123")).toBeInTheDocument();
  });
});
