/** @vitest-environment jsdom */
import "@testing-library/jest-dom/vitest";
import { describe, expect, it, vi, beforeEach } from "vite-plus/test";
import { render, screen, fireEvent, waitFor, act } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { McpAnswerReviewDialog } from "./McpAnswerReviewDialog";
import { useMcpAnswerBuffer } from "../state/use-mcp-answer-buffer";
import type { QuizQuestion } from "../state/types";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));

const questions: QuizQuestion[] = [
  {
    id: "q1",
    text: "艺术的认识功能主要体现在？",
    kind: "single",
    options: [
      { id: "A", text: "计算物质财富" },
      { id: "B", text: "认识社会生活、历史与人情人性" },
    ],
    blanks: 0,
    images: [],
  },
];

function BufferHarness() {
  const buffer = useMcpAnswerBuffer({ cid: "c1", taskId: "t1", enabled: true });
  if (!buffer) return <div>无缓冲</div>;
  return (
    <div>
      revision={buffer.revision} answers={Object.keys(buffer.answers).join(",")}
    </div>
  );
}

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(invoke).mockResolvedValue([]);
  vi.mocked(listen).mockResolvedValue(() => {});
});

describe("MCP 建议答案缓冲区", () => {
  it("监听当前试卷事件并按 revision 更新", async () => {
    let handler: Parameters<typeof listen>[1] | undefined;
    vi.mocked(listen).mockImplementation(async (event, cb) => {
      if (event === "uooc-mcp-answer-buffer") handler = cb;
      return () => {};
    });
    render(<BufferHarness />);
    await waitFor(() => expect(handler).toBeDefined());
    act(() => {
      handler!({
        event: "uooc-mcp-answer-buffer",
        id: 1,
        payload: {
          cid: "c1",
          taskId: "t1",
          revision: 1,
          replaceExisting: false,
          cleared: false,
          changes: [{ questionId: "q1", answer: ["B"] }],
        },
      });
    });
    expect(screen.getByText("revision=1 answers=q1")).toBeInTheDocument();
    act(() => {
      handler!({
        event: "uooc-mcp-answer-buffer",
        id: 1,
        payload: {
          cid: "c1",
          taskId: "t1",
          revision: 2,
          replaceExisting: false,
          cleared: false,
          changes: [{ questionId: "q1", answer: ["A"] }],
        },
      });
    });
    expect(screen.getByText("revision=2 answers=q1")).toBeInTheDocument();
  });

  it("忽略其他试卷的事件", async () => {
    let handler: Parameters<typeof listen>[1] | undefined;
    vi.mocked(listen).mockImplementation(async (event, cb) => {
      if (event === "uooc-mcp-answer-buffer") handler = cb;
      return () => {};
    });
    render(<BufferHarness />);
    await waitFor(() => expect(handler).toBeDefined());
    act(() => {
      handler!({
        event: "uooc-mcp-answer-buffer",
        id: 1,
        payload: {
          cid: "c2",
          taskId: "t1",
          revision: 1,
          replaceExisting: false,
          cleared: false,
          changes: [{ questionId: "q1", answer: ["B"] }],
        },
      });
    });
    expect(screen.getByText("revision= answers=")).toBeInTheDocument();
  });

  it("逐题对比并展示判题理由，支持应用与撤销", () => {
    const onApply = vi.fn();
    const onDiscard = vi.fn();
    render(
      <McpAnswerReviewDialog
        open={true}
        questions={questions}
        currentAnswers={{ q1: ["A"] }}
        buffer={{
          revision: 1,
          answers: { q1: ["B"] },
          reviews: [
            {
              questionId: "q1",
              answers: ["B"],
              probabilities: {},
              message: "艺术的认识功能帮助认识社会生活",
            },
          ],
        }}
        onClose={vi.fn()}
        onApply={onApply}
        onDiscard={onDiscard}
      />,
    );
    expect(screen.getByText(/应用 Agent 通过 MCP 提交的修改/)).toBeInTheDocument();
    expect(screen.getByText(/共 1 题建议，其中 1 题与当前作答不同/)).toBeInTheDocument();
    expect(screen.getByText(/当前：A\. 计算物质财富/)).toBeInTheDocument();
    expect(screen.getByText(/建议：B\. 认识社会生活/)).toBeInTheDocument();
    expect(screen.getByText(/理由：艺术的认识功能/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "应用修改" }));
    expect(onApply).toHaveBeenCalledOnce();
    fireEvent.click(screen.getByRole("button", { name: "撤销" }));
    expect(onDiscard).toHaveBeenCalledOnce();
  });
});

describe("MCP 建议答案缓冲区事件语义", () => {
  it("cleared 事件清空本地缓冲", async () => {
    let handler: Parameters<typeof listen>[1] | undefined;
    vi.mocked(listen).mockImplementation(async (event, cb) => {
      if (event === "uooc-mcp-answer-buffer") handler = cb;
      return () => {};
    });
    render(<BufferHarness />);
    await waitFor(() => expect(handler).toBeDefined());
    act(() => {
      handler!({
        event: "uooc-mcp-answer-buffer",
        id: 1,
        payload: {
          cid: "c1",
          taskId: "t1",
          revision: 1,
          replaceExisting: false,
          cleared: false,
          changes: [{ questionId: "q1", answer: ["B"] }],
        },
      });
    });
    expect(screen.getByText("revision=1 answers=q1")).toBeInTheDocument();
    act(() => {
      handler!({
        event: "uooc-mcp-answer-buffer",
        id: 2,
        payload: {
          cid: "c1",
          taskId: "t1",
          revision: 0,
          replaceExisting: true,
          cleared: true,
          changes: [],
        },
      });
    });
    expect(screen.getByText("revision= answers=")).toBeInTheDocument();
  });

  it("replaceExisting 事件清空旧题号", async () => {
    let handler: Parameters<typeof listen>[1] | undefined;
    vi.mocked(listen).mockImplementation(async (event, cb) => {
      if (event === "uooc-mcp-answer-buffer") handler = cb;
      return () => {};
    });
    render(<BufferHarness />);
    await waitFor(() => expect(handler).toBeDefined());
    act(() => {
      handler!({
        event: "uooc-mcp-answer-buffer",
        id: 1,
        payload: {
          cid: "c1",
          taskId: "t1",
          revision: 1,
          replaceExisting: false,
          cleared: false,
          changes: [{ questionId: "q1", answer: ["B"] }],
        },
      });
    });
    act(() => {
      handler!({
        event: "uooc-mcp-answer-buffer",
        id: 2,
        payload: {
          cid: "c1",
          taskId: "t1",
          revision: 2,
          replaceExisting: true,
          cleared: false,
          changes: [{ questionId: "q2", answer: ["A"] }],
        },
      });
    });
    expect(screen.getByText("revision=2 answers=q2")).toBeInTheDocument();
  });
});
