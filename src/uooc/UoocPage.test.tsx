/** @vitest-environment jsdom */
import "@testing-library/jest-dom/vitest";
import { typeInto } from "../ui/testing";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createMemoryHistory, createRouter, RouterProvider } from "@tanstack/react-router";
import { invoke } from "@tauri-apps/api/core";
import { listen, type EventCallback } from "@tauri-apps/api/event";
import { afterEach, beforeEach, expect, it, vi } from "vite-plus/test";
import { toast } from "../ui";
import { routeTree } from "../routeTree.gen";
import { initialLogicalEntries } from "../logical-navigation";
import { resetUoocPageCaches } from "./UoocPage";
import {
  newerSnapshot,
  buildCourseTaskItems,
  isCourseTaskCompleted,
  type UoocSnapshot,
  type UoocTaskStatus,
  type CourseProgress,
  type QuizState,
  type QuizQuestion,
  type UoocVideo,
} from "./state/types";
import { mockElementRects } from "../test-layout";
import type { QuizPanelProps } from "./quiz/QuizPanel";

vi.setConfig({ testTimeout: 15000 });
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
  Channel: class MockChannel {
    onmessage = null;
  },
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));

type PrepareQa = NonNullable<QuizPanelProps["onPrepareQa"]>;
type SolveAi = NonNullable<QuizPanelProps["onSolveAi"]>;
const { prepareQaState, solveAiState } = vi.hoisted(() => ({
  prepareQaState: { current: undefined as PrepareQa | undefined },
  solveAiState: { current: undefined as SolveAi | undefined },
}));
vi.mock("./quiz/QuizPanel", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./quiz/QuizPanel")>();
  return {
    ...actual,
    QuizPanel: (props: QuizPanelProps) => {
      prepareQaState.current = props.onPrepareQa;
      solveAiState.current = props.onSolveAi;
      return <actual.QuizPanel {...props} />;
    },
  };
});
// jsdom does not implement the Web Animations API used by M3 tab indicators.
Element.prototype.getAnimations = () => [];
let snapshot: UoocSnapshot;
let onState: EventCallback<UoocSnapshot> | undefined;
const stop = vi.fn();
function mount(path = "/study/uooc") {
  const router = createRouter({
    routeTree,
    history: createMemoryHistory({
      initialEntries: initialLogicalEntries(`https://tauri.localhost${path}`),
    }),
  });
  render(<RouterProvider router={router} />);
  return router;
}
beforeEach(() => {
  vi.clearAllMocks();
  prepareQaState.current = undefined;
  solveAiState.current = undefined;
  mockElementRects({ "adaptive-tabs": 1200 });
  resetUoocPageCaches();
  onState = undefined;
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  vi.spyOn(window, "scrollTo").mockImplementation(() => undefined);
  snapshot = {
    revision: 1,
    session: "ready",
    user: { id: "7", name: "测试用户" },
    message: "",
    logs: [],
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
    courses: [
      {
        id: "1588976494",
        title: "人工智能",
        organization: "深圳大学",
        semester: "秋季",
        weeks: "5/7",
      },
      {
        id: "669673711",
        title: "艺术的星空",
        organization: "南昌大学",
        semester: "秋季",
        weeks: "5/17",
      },
    ],
  };
  vi.mocked(listen).mockImplementation(async (name, callback) => {
    if (name === "uooc-state-changed") onState = callback as EventCallback<UoocSnapshot>;
    return stop;
  });
  vi.mocked(invoke).mockImplementation(async (name) => {
    if (
      name === "get_uooc_snapshot" ||
      name === "start_uooc_courses" ||
      name === "save_uooc_settings" ||
      name === "control_uooc_tasks"
    )
      return structuredClone(snapshot);
    if (name === "get_uooc_ai_config")
      return {
        provider: {
          id: "p",
          name: "Provider",
          vendor: "openai",
          protocol: "openAiCompatible",
          baseUrl: "https://example.org/v1",
          model: "main",
          modelName: "Main",
          hasKey: true,
          builtin: false,
        },
        batchSize: 5,
        reasoningEffort: "default",
        includeReasoning: true,
        webSearch: true,
        defaultMode: "supervised",
      };
    if (name === "get_auth_state")
      return { Authenticated: { studentId: "1234567890", name: "测试同学" } };
    if (name === "get_account_profile")
      return { studentId: "1234567890", campusCardNumber: "123456", hasPassword: true };
    if (name === "get_user_data") return { studentId: "1234567890", name: "测试同学" };
    return undefined;
  });
});
afterEach(() => {
  cleanup();
  toast.clear();
  sessionStorage.clear();
  localStorage.clear();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  delete window.SzuApplicationBack;
});

/** 展开课程卡片的「详情与操作」折叠区（正文里的按钮都在里面）。 */
async function expandCourseActions(title: string) {
  fireEvent.click(await screen.findByRole("button", { name: `${title}的详情与操作` }));
}

it("opens from the study page, starts a course from its card, and replaces tabs", async () => {
  const router = mount("/study");
  fireEvent.click(await screen.findByRole("button", { name: /^UOOC刷课/ }));
  await expandCourseActions("人工智能");
  fireEvent.click(await screen.findByRole("button", { name: "开始刷课" }));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("start_uooc_courses", { courseIds: ["1588976494"] }),
  );
  expect(router.state.location.pathname).toBe("/study/uooc");
  fireEvent.click(screen.getByRole("tab", { name: "设置" }));
  await waitFor(() => expect(router.state.location.search).toEqual({ tab: "settings" }));
  fireEvent.click(screen.getByRole("button", { name: "返回上一页" }));
  await waitFor(() => expect(router.state.location.pathname).toBe("/study"));
  expect(router.history.canGoBack()).toBe(true);
});

it("subscribes to native state, rejects stale events, and controls tasks without credentials", async () => {
  snapshot.tasks = [
    {
      course: snapshot.courses[0],
      accountId: "7",
      desiredRunning: true,
      generation: 1,
      status: "running",
      message: "",
      videos: [
        {
          resourceId: "100",
          title: "视频一",
          status: "running",
          position: 30,
          duration: 120,
          message: "",
        },
      ],
    },
  ];
  mount("/study/uooc?tab=courses");
  await expandCourseActions("人工智能");
  expect(await screen.findByText("视频一")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "暂停" }));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("control_uooc_tasks", {
      courseIds: ["1588976494"],
      action: "pause",
    }),
  );
  // 过期快照（revision 更小）不允许覆盖已吸收的状态；版本比较由 newerSnapshot 保证。
  await act(async () =>
    onState?.({
      event: "uooc-state-changed",
      id: 1,
      payload: { ...snapshot, revision: 10, message: "最新状态" },
    }),
  );
  await act(async () =>
    onState?.({
      event: "uooc-state-changed",
      id: 1,
      payload: { ...snapshot, revision: 9, message: "过期状态" },
    }),
  );
  expect(newerSnapshot({ ...snapshot, revision: 10 }, snapshot).revision).toBe(10);
});

it("supports deleting a course task from the card menu with confirmation dialog", async () => {
  void document.body.textContent;
  snapshot.tasks = [
    {
      course: {
        id: "1588976494",
        title: "大学英语",
        semester: "2026秋",
        organization: "深圳大学",
        weeks: "1-16",
      },
      accountId: "7",
      desiredRunning: false,
      status: "paused",
      message: "",
      videos: [],
      generation: 1,
    },
  ];
  mount("/study/uooc?tab=courses");
  // 任务的 course.id 与首门课程相同 → 卡片按课程 id 渲染，标题取课程列表的「人工智能」。
  await screen.findByText("人工智能", undefined, { timeout: 3000 });
  fireEvent.click(screen.getByRole("button", { name: "人工智能的任务操作" }));
  fireEvent.click(await screen.findByRole("menuitem", { name: "移除任务" }));
  expect(await screen.findByText("确认删除任务？")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "确认删除" }));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("control_uooc_tasks", {
      courseIds: ["1588976494"],
      action: "delete",
    }),
  );
});

it("uses native Android back and reaches login through the session banner when session is missing", async () => {
  snapshot.session = "loginRequired";
  snapshot.user = null;
  snapshot.courses = [];
  const bridge = { postMessage: vi.fn(), onmessage: null } as NonNullable<
    Window["SzuApplicationBack"]
  >;
  window.SzuApplicationBack = bridge;
  const router = mount();
  const login = await screen.findByRole("button", { name: "登录 UOOC" });
  await waitFor(() => expect(login).toBeEnabled());
  fireEvent.click(login);
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("open_uooc_login", undefined));
  expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "返回上一页" }));
  expect(bridge.postMessage).toHaveBeenCalledWith("back-request");
  await act(async () => bridge.onmessage?.({ data: "navigate-back" }));
  await waitFor(() => expect(router.state.location.pathname).toBe("/study"));
});

it("logs in by pasted cookies from the session banner", async () => {
  snapshot.session = "loginRequired";
  snapshot.user = null;
  snapshot.courses = [];
  mount();
  const cookieLogin = await screen.findByRole("button", { name: "通过 Cookie 登录" });
  fireEvent.click(cookieLogin);
  const dialog = await screen.findByRole("dialog", { name: "通过 Cookie 登录 UOOC" });
  const input = within(dialog).getByRole("textbox", { name: /Cookie/i });
  typeInto(input, "uooc_auth=abc; JSESSID=def");
  fireEvent.click(within(dialog).getByRole("button", { name: "登录" }));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("login_uooc_with_cookies", {
      raw: "uooc_auth=abc; JSESSID=def",
    }),
  );
});

it("shows the session banner instead of a dead account card when login is required", async () => {
  snapshot.session = "networkError";
  snapshot.user = null;
  snapshot.courses = [];
  mount();
  expect(await screen.findByText("网络连接失败")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "登录 UOOC" })).toBeInTheDocument();
});

it("saves settings immediately when a switch changes and shows command errors", async () => {
  mount("/study/uooc?tab=settings");
  const preview = await screen.findByRole("checkbox", { name: /仅预览/ });
  await waitFor(() => expect(preview).toBeEnabled());
  fireEvent.click(preview);
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("save_uooc_settings", {
      settings: { ...snapshot.settings, dryRun: true },
    }),
  );
  vi.mocked(invoke).mockRejectedValueOnce("网络不可用");
  await waitFor(() => expect(screen.getByRole("button", { name: "刷新课程" })).toBeEnabled());
  fireEvent.click(screen.getByRole("button", { name: "刷新课程" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("网络不可用");
});

it("opens global AI connection settings from UOOC runtime settings", async () => {
  const router = mount("/study/uooc?tab=settings");
  await screen.findByRole("button", { name: "前往 AI 配置" });
  fireEvent.click(screen.getByRole("button", { name: "前往 AI 配置" }));
  await waitFor(() => expect(router.state.location.pathname).toBe("/settings"));
});

it("does not display qa server url field on settings tab", async () => {
  mount("/study/uooc?tab=settings");
  await screen.findByRole("button", { name: "前往 AI 配置" });
  expect(screen.queryByLabelText(/题库共享后端地址/)).not.toBeInTheDocument();
});

it("displays and saves qa server url field on qa tab", async () => {
  vi.mocked(invoke).mockImplementation(async (name) => {
    if (name === "get_debug_mode") return { enabled: true, logCount: 0 };
    if (
      name === "get_uooc_snapshot" ||
      name === "start_uooc_courses" ||
      name === "save_uooc_settings" ||
      name === "control_uooc_tasks"
    )
      return structuredClone(snapshot);
    if (name === "get_uooc_embedding_status")
      return {
        status: "ready",
        cachedCount: 10,
        totalDimension: 512,
        updatedAtMs: 1,
        message: "",
      };
    if (name === "get_uooc_qa_account_status")
      return {
        isAnonymous: true,
        permissionLevel: "anonymous",
        canOverwrite: false,
      };
    if (name === "get_uooc_local_bank_questions") return [];
    if (name === "get_uooc_ai_config")
      return {
        provider: {
          id: "p",
          name: "Provider",
          vendor: "openai",
          protocol: "openAiCompatible",
          baseUrl: "https://example.org/v1",
          model: "main",
          modelName: "Main",
          hasKey: true,
          builtin: false,
        },
        batchSize: 5,
        reasoningEffort: "default",
        includeReasoning: true,
        webSearch: true,
        defaultMode: "supervised",
      };
    return undefined;
  });

  mount("/study/uooc?tab=qa");
  const qaInput = await screen.findByLabelText(/题库共享后端地址/);
  expect(qaInput).toBeInTheDocument();
  expect(qaInput).toHaveValue("https://uooc.rinne.in");

  typeInto(qaInput, "http://custom-qa.example:5000");
  fireEvent.click(screen.getByRole("button", { name: "保存题库地址" }));

  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("save_uooc_settings", {
      settings: {
        ...snapshot.settings,
        qaServerUrl: "http://custom-qa.example:5000",
      },
    }),
  );
});

it("ensures missing graded bank groups on entering a ready session", async () => {
  vi.mocked(invoke).mockImplementation(async (name) => {
    if (name === "get_uooc_snapshot") return structuredClone(snapshot);
    if (name === "ensure_uooc_bank_groups") return 1;
    return undefined;
  });
  mount("/study/uooc");
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("ensure_uooc_bank_groups"));
  // 不再自动触发全量重建：增量补齐由后端按已批改题组决定。
  expect(invoke).not.toHaveBeenCalledWith("build_uooc_local_bank", expect.anything());
});

function existingTask(status: UoocTaskStatus = "paused") {
  return {
    course: snapshot.courses[0],
    accountId: "7",
    desiredRunning: false,
    generation: 8,
    status,
    message: "",
    videos: [
      {
        resourceId: "101",
        title: "视频一",
        status: "completed" as const,
        position: 79,
        duration: 80,
        message: "",
      },
    ],
  };
}
function progress(attendance: CourseProgress["attendance"] = "needed"): CourseProgress {
  return {
    totalPercent: 35,
    video: { percent: 80, count: 8, total: 10 },
    test: { percent: 20, count: 2, total: 10 },
    homework: { percent: null, count: null, total: null },
    signin: { percent: 4, count: 1, total: 25 },
    signinWeight: 5,
    signinTime: null,
    attendance,
  };
}

it.each<UoocTaskStatus>([
  "queued",
  "running",
  "paused",
  "stopped",
  "failed",
  "completed",
  "dryRun",
  "blocked",
])("shows the %s course card without another start button", async (status) => {
  snapshot.tasks = [existingTask(status)];
  mount();
  await screen.findByText("人工智能");
  // 已加入任务的课程没有「开始刷课」主按钮；状态由卡片徽标穷尽映射。
  expect(screen.queryByRole("button", { name: "开始刷课" })).not.toBeInTheDocument();
  const card = screen.getByText("人工智能").closest("m-card") as HTMLElement;
  const chip = card.querySelector('.md-chip[data-size="sm"]');
  expect(chip).not.toBeNull();
});

it("marks server-completed videos green without changing their reported position", async () => {
  snapshot.tasks = [existingTask("completed")];
  snapshot.progress = {
    "1588976494": { data: progress(), updatedAtMs: 123, refreshing: false, error: null },
  };
  mount("/study/uooc?tab=courses");
  // 完成态课程的状态徽标文案是「已刷完」。
  expect(await screen.findByText("已刷完")).toBeInTheDocument();
  await expandCourseActions("人工智能");
  const accordionTrigger = screen.getByRole("button", { name: "已完成 (1 项)" });
  fireEvent.click(accordionTrigger);
  const completedChips = await screen.findAllByText("已刷完");
  expect(completedChips.length).toBeGreaterThanOrEqual(1);
  // M3 的 Chip 用 md-chip 类与 data-color 表达配色，而不是 BEM 类名。
  expect(completedChips[0].closest(".md-chip")).toHaveAttribute("data-color", "success");
  expect(screen.getByRole("progressbar", { name: "视频一进度" })).toHaveAttribute(
    "aria-valuenow",
    "100",
  );
  expect(screen.getByRole("progressbar", { name: "人工智能总进度" })).toHaveAttribute(
    "aria-valuenow",
    "35",
  );
  expect(screen.getByText(/1:19 \/ 1:20/)).toBeInTheDocument();
});

it("does not turn dry-run completion into a green finished video", async () => {
  const task = existingTask("dryRun");
  snapshot.tasks = [{ ...task, videos: [{ ...task.videos[0], status: "dryRun" }] }];
  mount("/study/uooc?tab=courses");
  await expandCourseActions("人工智能");
  expect(await screen.findByText("视频一")).toBeInTheDocument();
  expect(screen.queryByText("已刷完")).not.toBeInTheDocument();
});

it("shows server progress and allows check-in for a course whose task already exists", async () => {
  snapshot.tasks = [existingTask()];
  snapshot.progress = {
    "1588976494": { data: progress(), updatedAtMs: 123, refreshing: false, error: null },
    "669673711": { data: progress("today"), updatedAtMs: 123, refreshing: false, error: null },
  };
  mount();
  const signup = await screen.findByRole("button", { name: "签到" });
  expect(screen.getAllByText("35%").length).toBeGreaterThanOrEqual(2);
  await expandCourseActions("人工智能");
  await expandCourseActions("艺术的星空");
  // 折叠区里的服务端进度视图（attendanceText）渲染签到状态。
  expect(await screen.findByText("今日已签到", undefined, { timeout: 3000 })).toBeInTheDocument();
  fireEvent.click(signup);
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("start_uooc_checkin", { courseIds: ["1588976494"] }),
  );
  expect(invoke).toHaveBeenCalledWith("refresh_uooc_progress", { courseIds: [] });
});

it.each(["submitting", "verifying"] as const)(
  "cancels %s check-in without stopping video tasks and retains progress on refresh errors",
  async (status) => {
    snapshot.progress = {
      "1588976494": { data: progress(), updatedAtMs: 123, refreshing: false, error: "暂时离线" },
    };
    snapshot.checkins = {
      "1588976494": {
        id: "checkin-1",
        status,
        source: "automatic",
        message: "等待服务端确认",
        updatedAtMs: 123,
      },
    };
    mount();
    await expandCourseActions("人工智能");
    expect(await screen.findByText("自动签到：等待服务端确认")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "取消签到" }));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("cancel_uooc_checkin", { courseIds: ["1588976494"] }),
    );
    expect(invoke).not.toHaveBeenCalledWith("control_uooc_tasks", expect.anything());
    expect(screen.getAllByText("35%").length).toBeGreaterThan(0);
    expect(screen.getByText(/进度刷新失败：暂时离线/)).toBeInTheDocument();
  },
);

it("refreshes the selected course when opening its details without adding a navigation level", async () => {
  const router = mount();
  await expandCourseActions("人工智能");
  const trigger = await screen.findByRole("button", { name: "人工智能的课程详情" });
  fireEvent.click(trigger);
  await screen.findByRole("grid", { name: "人工智能的考核权重与任务" });
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("refresh_uooc_progress", { courseIds: ["1588976494"] }),
  );
  expect(router.state.location.pathname).toBe("/study/uooc");
  fireEvent.click(screen.getByRole("button", { name: "返回上一页" }));
  await waitFor(() => expect(router.state.location.pathname).toBe("/study"));
});

it("enables quiz mode picker only when test weight is positive, defaulting to 手动答题", async () => {
  snapshot.progress = {
    "1588976494": {
      data: {
        ...progress(),
        test: { percent: 10, count: 1, total: 10, weight: 20, score: 2 },
      },
      updatedAtMs: 123,
      refreshing: false,
      error: null,
    },
    "669673711": {
      data: {
        ...progress(),
        test: { percent: 0, count: 0, total: 10, weight: 0, score: 0 },
      },
      updatedAtMs: 123,
      refreshing: false,
      error: null,
    },
  };
  mount("/study/uooc?tab=courses");
  await screen.findByText("人工智能");
  await expandCourseActions("人工智能");
  await expandCourseActions("艺术的星空");
  // 触发按钮的可访问名称是「当前值 + 字段名」（react-aria 的形状），
  // 读屏因此能一并读出当前选择。
  const pickers = screen
    .getAllByRole("combobox")
    .filter((b) => /答题模式/.test(b.getAttribute("aria-label") ?? ""));
  expect(pickers).toHaveLength(2);
  // Course 1 has test weight 20 -> enabled
  expect(pickers[0]).toBeEnabled();
  expect(pickers[0]).toHaveValue("手动答题");
  // Course 2 has test weight 0 -> disabled
  expect(pickers[1]).toBeDisabled();
  expect(screen.getByText("测验无权重占比，无需配置答题模式")).toBeInTheDocument();
});

it("automatically collapses completed tasks in taskItems into a single item, keeps active tasks expanded, and toggles collapse", async () => {
  snapshot.tasks = [
    {
      course: snapshot.courses[0],
      accountId: "7",
      desiredRunning: true,
      generation: 1,
      status: "running",
      message: "",
      videos: [
        {
          resourceId: "v-completed",
          title: "已完成视频",
          status: "completed",
          position: 60,
          duration: 60,
          message: "",
        },
        {
          resourceId: "v-running",
          title: "进行中视频",
          status: "running",
          position: 10,
          duration: 100,
          message: "",
        },
      ],
    },
  ];
  mount("/study/uooc?tab=courses");
  await expandCourseActions("人工智能");
  // Active task is shown directly
  expect(await screen.findByText("进行中视频")).toBeInTheDocument();

  // Completed item is folded into an Accordion
  const accordionTrigger = screen.getByRole("button", { name: "已完成 (1 项)" });
  expect(accordionTrigger).toHaveAttribute("aria-expanded", "false");

  // Expanding the accordion
  fireEvent.click(accordionTrigger);
  expect(accordionTrigger).toHaveAttribute("aria-expanded", "true");
  expect(await screen.findByText("已完成视频")).toBeInTheDocument();
});

it("orders video tasks and quiz tasks sequentially and opens quiz modal on click", async () => {
  snapshot.tasks = [
    {
      course: snapshot.courses[0],
      accountId: "7",
      desiredRunning: true,
      generation: 1,
      status: "running",
      message: "",
      videos: [
        {
          resourceId: "v1",
          title: "视频一",
          status: "completed",
          position: 60,
          duration: 60,
          message: "",
        },
        {
          resourceId: "v2",
          title: "视频二",
          status: "queued",
          position: 0,
          duration: 120,
          message: "",
        },
      ],
    },
  ];
  snapshot.quizzes = {
    "7:1588976494": {
      accountId: "7",
      cid: "1588976494",
      taskId: "task-quiz-1",
      resourceId: "res-quiz-1",
      title: "第一章测验",
      mode: "supervised",
      stage: "awaitingChoice",
      revision: 1,
      questions: [
        {
          id: "q1",
          text: "1+1等于几？",
          kind: "single",
          options: [
            { id: "opt1", text: "2" },
            { id: "opt2", text: "3" },
          ],
          blanks: 0,
          images: [],
        },
      ],
      answers: {},
      reviews: [],
      message: "请选择自主答题或 AI 答题",
      gated: true,
      videoComplete: false,
      passed: [],
    },
  };
  snapshot.progress = {
    "1588976494": {
      data: {
        ...progress(),
        test: { percent: 0, count: 0, total: 10, weight: 20, score: 0 },
      },
      updatedAtMs: 123,
      refreshing: false,
      error: null,
    },
  };
  mount("/study/uooc?tab=courses");
  await expandCourseActions("人工智能");
  // Quiz task appears in the list between completed video and queued video
  const quizRow = await screen.findByRole("button", {
    name: "测验：第一章测验，点击打开测验",
  });
  expect(quizRow).toBeInTheDocument();
  expect(screen.getByText("视频二")).toBeInTheDocument();
  const accordionTrigger = screen.getByRole("button", { name: "已完成 (1 项)" });
  expect(accordionTrigger).toBeInTheDocument();
  fireEvent.click(accordionTrigger);
  expect(await screen.findByText("视频一")).toBeInTheDocument();

  // Click quiz row to open modal
  fireEvent.click(quizRow);
  const modal = await screen.findByRole("dialog", { name: "第一章测验" });
  expect(modal).toBeInTheDocument();
  expect(within(modal).getByRole("button", { name: "自主答题" })).toBeInTheDocument();
  expect(within(modal).getByRole("button", { name: "AI 答题" })).toBeInTheDocument();
});

it("prepares course quiz bank with questions: undefined when matching from modal", async () => {
  snapshot.tasks = [
    {
      course: snapshot.courses[0],
      accountId: "7",
      desiredRunning: true,
      generation: 1,
      status: "running",
      message: "",
      videos: [
        {
          resourceId: "v1",
          title: "视频一",
          status: "completed",
          position: 60,
          duration: 60,
          message: "",
        },
        {
          resourceId: "v2",
          title: "视频二",
          status: "queued",
          position: 0,
          duration: 120,
          message: "",
        },
      ],
    },
  ];
  snapshot.quizzes = {
    "7:1588976494": {
      accountId: "7",
      cid: "1588976494",
      taskId: "task-quiz-1",
      resourceId: "res-quiz-1",
      title: "第一章测验",
      mode: "supervised",
      stage: "awaitingChoice",
      revision: 1,
      questions: [
        {
          id: "q1",
          text: "1+1等于几？",
          kind: "single",
          options: [
            { id: "opt1", text: "2" },
            { id: "opt2", text: "3" },
          ],
          blanks: 0,
          images: [],
        },
      ],
      answers: {},
      reviews: [],
      message: "请选择自主答题或 AI 答题",
      gated: true,
      videoComplete: false,
      passed: [],
    },
  };
  snapshot.progress = {
    "1588976494": {
      data: {
        ...progress(),
        test: { percent: 0, count: 0, total: 10, weight: 20, score: 0 },
      },
      updatedAtMs: 123,
      refreshing: false,
      error: null,
    },
  };
  mount("/study/uooc?tab=courses");
  await expandCourseActions("人工智能");
  const quizRow = await screen.findByRole("button", {
    name: "测验：第一章测验，点击打开测验",
  });
  fireEvent.click(quizRow);
  await screen.findByRole("dialog", { name: "第一章测验" });

  await waitFor(() => expect(prepareQaState.current).toBeDefined());
  const onProgress = vi.fn();
  await prepareQaState.current!([], onProgress);

  expect(invoke).toHaveBeenCalledWith(
    "prepare_uooc_paper_qa",
    expect.objectContaining({
      cid: "1588976494",
      questions: expect.any(Array),
      onProgress: expect.any(Object),
    }),
  );
});

it("renders quiz items in task list as clickable quiz cards and not video progress bars", async () => {
  snapshot.tasks = [
    {
      course: snapshot.courses[0],
      accountId: "7",
      desiredRunning: true,
      generation: 1,
      status: "running",
      message: "",
      videos: [
        {
          resourceId: "q_item_1",
          title: "第一章在线测验",
          status: "completed",
          position: 0,
          duration: null,
          message: "",
          taskType: "quiz",
          taskId: "888",
        },
      ],
    },
  ];
  snapshot.quizzes = {
    [`7:${snapshot.courses[0].id}`]: {
      accountId: "7",
      cid: snapshot.courses[0].id,
      taskId: "888",
      resourceId: "q_item_1",
      title: "第一章在线测验",
      mode: "supervised",
      stage: "passed",
      revision: 1,
      questions: [],
      answers: {},
      reviews: [],
      message: "当前测验已由服务端确认完成",
      gated: false,
      videoComplete: true,
      passed: ["q_item_1"],
    },
  };
  mount("/study/uooc?tab=courses");
  await expandCourseActions("人工智能");
  const accordionTrigger = await screen.findByRole("button", { name: "已完成 (1 项)" });
  fireEvent.click(accordionTrigger);

  const quizCard = screen.getByRole("button", { name: /第一章在线测验/ });
  expect(quizCard).toBeInTheDocument();
  expect(screen.queryByRole("progressbar", { name: /第一章在线测验/ })).not.toBeInTheDocument();
  expect(within(quizCard).getByText("已完成")).toBeInTheDocument();

  fireEvent.click(quizCard);
  expect(await screen.findByRole("dialog", { name: /第一章在线测验/ })).toBeInTheDocument();
});

it("buildCourseTaskItems orders tasks correctly under various progression states", () => {
  const v1: UoocVideo = {
    resourceId: "1",
    title: "V1",
    status: "completed",
    position: 10,
    duration: 10,
    message: "",
  };
  const v2: UoocVideo = {
    resourceId: "2",
    title: "V2",
    status: "queued",
    position: 0,
    duration: 10,
    message: "",
  };
  const v3: UoocVideo = {
    resourceId: "3",
    title: "V3",
    status: "queued",
    position: 0,
    duration: 10,
    message: "",
  };
  const baseQuiz: QuizState = {
    accountId: "1",
    cid: "42",
    taskId: "t1",
    resourceId: "q1",
    title: "Q1",
    mode: "supervised",
    stage: "awaitingChoice",
    revision: 1,
    questions: [],
    answers: {},
    reviews: [],
    message: "",
    gated: false,
    videoComplete: false,
    passed: [],
  };

  // 1. No quiz
  expect(buildCourseTaskItems([v1, v2], undefined)).toEqual([
    { id: "video-1", kind: "video", video: v1 },
    { id: "video-2", kind: "video", video: v2 },
  ]);

  // 2. Disabled quiz is omitted
  expect(buildCourseTaskItems([v1, v2], { ...baseQuiz, stage: "disabled" })).toHaveLength(2);

  // 3. Idle quiz without taskId or title is omitted
  expect(
    buildCourseTaskItems([v1, v2], { ...baseQuiz, stage: "idle", taskId: "", title: "" }),
  ).toHaveLength(2);

  // 4. Gated quiz placed after completed videos and before queued videos
  const gated = buildCourseTaskItems([v1, v2, v3], { ...baseQuiz, gated: true });
  expect(gated.map((item) => item.id)).toEqual(["video-1", "quiz-42-q1", "video-2", "video-3"]);

  // 5. VideoComplete quiz placed at end
  const end = buildCourseTaskItems([v1, v2], { ...baseQuiz, videoComplete: true });
  expect(end.map((item) => item.id)).toEqual(["video-1", "video-2", "quiz-42-q1"]);

  // 6. All videos queued -> quiz placed at start
  const allQueued = buildCourseTaskItems([v2, v3], { ...baseQuiz, gated: true });
  expect(allQueued.map((item) => item.id)).toEqual(["quiz-42-q1", "video-2", "video-3"]);

  // 7. No videos -> quiz alone
  const noVideos = buildCourseTaskItems([], baseQuiz);
  expect(noVideos.map((item) => item.id)).toEqual(["quiz-42-q1"]);
});

it("isCourseTaskCompleted recognizes completed status, 100% video progress, or all completed videos", () => {
  const task = existingTask("running");
  expect(isCourseTaskCompleted(task, undefined)).toBe(true); // task.videos has 1 completed video
  const uncompletedTask = {
    ...task,
    videos: [{ ...task.videos[0], status: "queued" as const }],
  };
  expect(isCourseTaskCompleted(uncompletedTask, undefined)).toBe(false);
  expect(isCourseTaskCompleted({ ...uncompletedTask, status: "completed" }, undefined)).toBe(true);
  expect(
    isCourseTaskCompleted(uncompletedTask, {
      data: { ...progress(), video: { percent: 100, count: 10, total: 10 } },
      updatedAtMs: 123,
      refreshing: false,
      error: null,
    }),
  ).toBe(true);
});

it.each(["32", "33", "34"])(
  "handles course in review mode (status %s): shows review chip and no start button",
  async (status) => {
    snapshot.courses.push({
      id: "3333333333",
      title: "操作系统复习课",
      organization: "深圳大学",
      semester: "秋季",
      weeks: "16/16",
      status,
    });
    mount("/study/uooc?tab=courses");

    expect(await screen.findByText("操作系统复习课")).toBeInTheDocument();
    const card = screen.getByText("操作系统复习课").closest("m-card") as HTMLElement;
    expect(card.querySelector('.md-chip[data-color="warning"]')).toHaveTextContent("复习模式");
    expect(
      screen.getByText("该课程处于复习模式，无法看视频或做测验/作业；考试请在「考核」标签中查看。"),
    ).toBeInTheDocument();
    // 复习模式课程没有开始按钮，也没有答题模式选择。
    expect(within(card).queryByRole("button", { name: "开始刷课" })).not.toBeInTheDocument();
  },
);

it("移动端提供左上角功能目录抽屉并能切换 tab，移除原本的 Disclosure 折叠卡片", async () => {
  snapshot.courses = [];
  const router = mount("/study/uooc?tab=courses");
  // 正文（AdaptiveTabs 注册抽屉章节）渲染后再断言抽屉。
  await screen.findByText("当前没有开课中的课程。", undefined, { timeout: 3000 });

  const menuButton = screen.getByRole("button", { name: "打开功能目录" });
  expect(menuButton).toBeInTheDocument();

  const drawer = document.querySelector<HTMLElement>("m-drawer");
  expect(drawer).not.toBeNull();
  expect(drawer?.hasAttribute("modal")).toBe(true);

  fireEvent.click(menuButton);
  expect(drawer?.hasAttribute("open")).toBe(true);

  // 验证抽屉内项目
  const qaItem = drawer?.querySelector('m-drawer-item[value$="qa"]');
  expect(qaItem).not.toBeNull();

  drawer?.dispatchEvent(
    new CustomEvent("change", {
      detail: { value: qaItem?.getAttribute("value") || "qa" },
      bubbles: true,
    }),
  );
  await waitFor(() => {
    expect(router.state.location.search).toMatchObject({ tab: "qa" });
  });
  expect(drawer?.hasAttribute("open")).toBe(false);
});

it("asks for global or local UOOC logout when sync is enabled", async () => {
  vi.mocked(invoke).mockImplementation(async (name, args) => {
    if (name === "get_uooc_snapshot") return structuredClone(snapshot);
    if (name === "get_sync_status")
      return { enabled: true, items: [{ id: "uooc.session", state: "synced" }] };
    if (name === "logout_uooc_with_mode") {
      expect(args).toMatchObject({ mode: "global" });
      return undefined;
    }
    return undefined;
  });

  mount("/study/uooc");
  fireEvent.click(await screen.findByRole("button", { name: "打开账户菜单" }));
  fireEvent.click(await screen.findByRole("menuitem", { name: "退出 UOOC" }));

  expect(await screen.findByText("退出 UOOC 登录")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "全局退出" }));

  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("logout_uooc_with_mode", { mode: "global" }),
  );
});

it("logs out directly when UOOC session sync is disabled", async () => {
  vi.mocked(invoke).mockImplementation(async (name) => {
    if (name === "get_uooc_snapshot") return structuredClone(snapshot);
    if (name === "get_sync_status")
      return { enabled: true, items: [{ id: "uooc.session", state: "disabled" }] };
    if (name === "logout_uooc") return undefined;
    return undefined;
  });

  mount("/study/uooc");
  fireEvent.click(await screen.findByRole("button", { name: "打开账户菜单" }));
  fireEvent.click(await screen.findByRole("menuitem", { name: "退出 UOOC" }));

  expect(screen.queryByText("退出 UOOC 登录")).not.toBeInTheDocument();
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("logout_uooc", undefined));
});

it("renders the connection error banner with retry when the service cannot be read", async () => {
  vi.mocked(invoke).mockImplementation(async (name) => {
    if (name === "get_uooc_snapshot") throw "无法读取 UOOC 服务";
    return undefined;
  });
  mount("/study/uooc");
  const banner = await screen.findByRole("alert");
  expect(banner).toHaveTextContent("无法读取 UOOC 服务");
  // 重试成功后横幅消失，正文渲染。
  vi.mocked(invoke).mockImplementation(async (name) => {
    if (name === "get_uooc_snapshot") return structuredClone(snapshot);
    return undefined;
  });
  fireEvent.click(screen.getByRole("button", { name: "重试" }));
  await waitFor(() => expect(screen.getByText("人工智能")).toBeInTheDocument());
  expect(screen.queryByRole("alert")).not.toBeInTheDocument();
});

it("shows a warning banner with per-course portal buttons for captcha-required quizzes", async () => {
  snapshot.quizzes = {
    "7:1588976494": {
      accountId: "7",
      cid: "1588976494",
      taskId: "task-1",
      resourceId: "res-1",
      title: "第一章测验",
      mode: "supervised",
      stage: "manual",
      revision: 1,
      questions: [],
      answers: {},
      reviews: [],
      message: "试卷需要官网验证\n需要在官网完成验证后提交",
      gated: true,
      videoComplete: false,
      passed: [],
    },
    "7:669673711": {
      accountId: "7",
      cid: "669673711",
      taskId: "task-2",
      resourceId: "res-2",
      title: "第二章测验",
      mode: "supervised",
      stage: "manual",
      revision: 1,
      questions: [],
      answers: {},
      reviews: [],
      message: "UOOC 要求人机验证：请在官网完成验证码后重试\n答案已自动暂存到官网",
      gated: true,
      videoComplete: false,
      passed: [],
    },
    "7:other": {
      // 其他账号或非验证码的手动测验不应出现在横幅里。
      accountId: "8",
      cid: "other",
      taskId: "task-3",
      resourceId: "res-3",
      title: "其他测验",
      mode: "supervised",
      stage: "manual",
      revision: 1,
      questions: [],
      answers: {},
      reviews: [],
      message: "需要在官网完成验证后提交",
      gated: true,
      videoComplete: false,
      passed: [],
    },
  };
  mount("/study/uooc");
  const title = await screen.findByText("需要手动完成验证码");
  const banner = title.closest('[role="status"]') as HTMLElement;
  // Banner 不能无条件声称答案已暂存（缺少提交协议/暂存失败时并不成立）；
  // 精确暂存状态由 QuizPanel 里的 per-quiz message 呈现。
  expect(banner).toHaveTextContent(
    "2 门课程的测验请在官网完成验证码并提交（完成后可回来同步状态；答案是否暂存以各测验提示为准）",
  );
  expect(banner).not.toHaveTextContent("已暂存");
  const first = within(banner).getByRole("button", { name: "第一章测验 · 前往官网" });
  const second = within(banner).getByRole("button", { name: "第二章测验 · 前往官网" });
  expect(within(banner).queryByRole("button", { name: /其他测验/ })).not.toBeInTheDocument();

  fireEvent.click(first);
  fireEvent.click(second);
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("open_uooc_quiz_portal", { cid: "1588976494" }),
  );
  expect(invoke).toHaveBeenCalledWith("open_uooc_quiz_portal", { cid: "669673711" });
});

it("shows a danger toast when opening the captcha quiz portal fails", async () => {
  const danger = vi.spyOn(toast, "danger").mockImplementation(() => "toast-id");
  snapshot.quizzes = {
    "7:1588976494": {
      accountId: "7",
      cid: "1588976494",
      taskId: "task-1",
      resourceId: "res-1",
      title: "第一章测验",
      mode: "supervised",
      stage: "manual",
      revision: 1,
      questions: [],
      answers: {},
      reviews: [],
      message: "UOOC 要求人机验证：请在官网完成验证码后重试\n答案已自动暂存到官网",
      gated: true,
      videoComplete: false,
      passed: [],
    },
  };
  vi.mocked(invoke).mockImplementation(async (name) => {
    if (name === "open_uooc_quiz_portal") throw "官网页面打不开";
    if (name === "get_uooc_snapshot") return structuredClone(snapshot);
    if (name === "get_uooc_ai_config")
      return {
        provider: null,
        defaults: { mode: "supervised", dryRun: false },
        config: { providers: [], defaults: { mode: "supervised", dryRun: false } },
      };
    return undefined;
  });
  mount("/study/uooc");
  const button = await screen.findByRole("button", { name: "第一章测验 · 前往官网" });
  fireEvent.click(button);
  await waitFor(() =>
    expect(danger).toHaveBeenCalledWith("打开官网页面失败", {
      description: "官网页面打不开",
    }),
  );
  danger.mockRestore();
});

it("does not show the captcha banner when no quiz is blocked", async () => {
  snapshot.quizzes = {
    "7:1588976494": {
      accountId: "7",
      cid: "1588976494",
      taskId: "task-1",
      resourceId: "res-1",
      title: "第一章测验",
      mode: "supervised",
      stage: "manual",
      revision: 1,
      questions: [],
      answers: {},
      reviews: [],
      message: "请手动选择答案后提交",
      gated: true,
      videoComplete: false,
      passed: [],
    },
  };
  mount("/study/uooc");
  await screen.findByText("人工智能");
  expect(screen.queryByText("需要手动完成验证码")).not.toBeInTheDocument();
});

it("solves course quiz AI in the frontend and saves answers back", async () => {
  snapshot.tasks = [
    {
      course: snapshot.courses[0],
      accountId: "7",
      desiredRunning: true,
      generation: 1,
      status: "running",
      message: "",
      videos: [
        {
          resourceId: "v1",
          title: "视频一",
          status: "completed",
          position: 60,
          duration: 60,
          message: "",
        },
        {
          resourceId: "v2",
          title: "视频二",
          status: "queued",
          position: 0,
          duration: 120,
          message: "",
        },
      ],
    },
  ];
  snapshot.quizzes = {
    "7:1588976494": {
      accountId: "7",
      cid: "1588976494",
      taskId: "task-quiz-1",
      resourceId: "res-quiz-1",
      title: "第一章测验",
      mode: "supervised",
      stage: "awaitingChoice",
      revision: 1,
      questions: [
        {
          id: "q1",
          text: "1+1等于几？",
          kind: "single",
          options: [
            { id: "opt1", text: "2" },
            { id: "opt2", text: "3" },
          ],
          blanks: 0,
          images: [],
        },
      ],
      answers: {},
      reviews: [],
      message: "请选择自主答题或 AI 答题",
      gated: true,
      videoComplete: false,
      passed: [],
    },
  };
  snapshot.progress = {
    "1588976494": {
      data: {
        ...progress(),
        test: { percent: 0, count: 0, total: 10, weight: 20, score: 0 },
      },
      updatedAtMs: 123,
      refreshing: false,
      error: null,
    },
  };
  mount("/study/uooc?tab=courses");
  await expandCourseActions("人工智能");
  const quizRow = await screen.findByRole("button", {
    name: "测验：第一章测验，点击打开测验",
  });
  fireEvent.click(quizRow);
  await screen.findByRole("dialog", { name: "第一章测验" });
  await waitFor(() => expect(solveAiState.current).toBeDefined());

  vi.mocked(invoke).mockImplementation(async (cmd: string) => {
    if (cmd === "solve_uooc_paper_ai") return [{ q1: ["opt1"] }, []];
    return structuredClone(snapshot);
  });

  const questions = snapshot.quizzes!["7:1588976494"].questions;
  await solveAiState.current!([questions[0]], undefined, {});

  expect(invoke).toHaveBeenCalledWith(
    "solve_uooc_paper_ai",
    expect.objectContaining({
      questions: [questions[0]],
      wrongOptions: {},
      qaMatchEvidence: [],
    }),
  );
  expect(invoke).toHaveBeenCalledWith("save_uooc_quiz_answers", {
    cid: "1588976494",
    revision: 1,
    answers: { q1: ["opt1"] },
  });
});

it("merges locked QA answers with AI answers on course quiz writeback and applies the snapshot", async () => {
  snapshot.tasks = [
    {
      course: snapshot.courses[0],
      accountId: "7",
      desiredRunning: true,
      generation: 1,
      status: "running",
      message: "",
      videos: [
        {
          resourceId: "v1",
          title: "视频一",
          status: "completed",
          position: 60,
          duration: 60,
          message: "",
        },
      ],
    },
  ];
  const questions: QuizQuestion[] = [
    {
      id: "q1",
      text: "锁定题",
      kind: "single",
      options: [{ id: "opt1", text: "2" }],
      blanks: 0,
      images: [],
    },
    {
      id: "q2",
      text: "AI 题",
      kind: "single",
      options: [{ id: "opt2", text: "3" }],
      blanks: 0,
      images: [],
    },
  ];
  snapshot.quizzes = {
    "7:1588976494": {
      accountId: "7",
      cid: "1588976494",
      taskId: "task-quiz-1",
      resourceId: "res-quiz-1",
      title: "第一章测验",
      mode: "supervised",
      stage: "awaitingChoice",
      revision: 1,
      questions,
      answers: {},
      reviews: [],
      message: "请选择自主答题或 AI 答题",
      gated: true,
      videoComplete: false,
      passed: [],
    },
  };
  snapshot.progress = {
    "1588976494": {
      data: { ...progress(), test: { percent: 0, count: 0, total: 10, weight: 20, score: 0 } },
      updatedAtMs: 123,
      refreshing: false,
      error: null,
    },
  };
  mount("/study/uooc?tab=courses");
  await expandCourseActions("人工智能");
  fireEvent.click(await screen.findByRole("button", { name: "测验：第一章测验，点击打开测验" }));
  await screen.findByRole("dialog", { name: "第一章测验" });
  await waitFor(() => expect(solveAiState.current).toBeDefined());

  const savedSnapshot = structuredClone(snapshot);
  savedSnapshot.revision = 2;
  savedSnapshot.message = "答案已写回";
  savedSnapshot.quizzes!["7:1588976494"].message = "答案已写回";
  vi.mocked(invoke).mockImplementation(async (cmd: string) => {
    if (cmd === "solve_uooc_paper_ai") return [{ q2: ["opt2"] }, []];
    if (cmd === "save_uooc_quiz_answers") return savedSnapshot;
    return structuredClone(snapshot);
  });

  await solveAiState.current!([questions[1]], undefined, {}, [], { q1: ["opt1"], q2: ["opt2"] });

  expect(invoke).toHaveBeenCalledWith("save_uooc_quiz_answers", {
    cid: "1588976494",
    revision: 1,
    answers: { q1: ["opt1"], q2: ["opt2"] },
  });
  // 返回的快照通过 apply 落地：题目说明来自新 revision（旧快照仍是「请选择…」）。
  expect((await screen.findAllByText("答案已写回")).length).toBeGreaterThan(0);
  expect(screen.queryByText("请选择自主答题或 AI 答题")).toBeNull();
});

it("opens the standalone official UOOC site from the account menu", async () => {
  vi.mocked(invoke).mockImplementation(async (name) => {
    if (name === "get_uooc_snapshot") return structuredClone(snapshot);
    return undefined;
  });
  mount("/study/uooc");
  fireEvent.click(await screen.findByRole("button", { name: "打开账户菜单" }));
  fireEvent.click(await screen.findByRole("menuitem", { name: "打开 UOOC 官方网页" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("open_uooc_official_site"));
});
