/** @vitest-environment jsdom */
import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { createMemoryHistory, createRouter, RouterProvider } from "@tanstack/react-router";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { afterEach, beforeEach, expect, it, vi } from "vite-plus/test";
import { routeTree } from "../routeTree.gen";
import { initialLogicalEntries } from "../logical-navigation";
import { snapshotFixture } from "./testing/fixtures";
import { hostOf } from "../ui/testing";
import type { Snapshot } from "./model";
import { openPublicUrl } from "../app-content/external";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));
vi.mock("../app-content/external", () => ({ openPublicUrl: vi.fn().mockResolvedValue(undefined) }));
Element.prototype.getAnimations = () => [];
const actions: { type: string; [key: string]: unknown }[] = [];
let snapshot: Snapshot;
let auth = "ready";
let restoreEnrollmentIdentity: (() => Promise<void>) | undefined;
function mount(path = "/study/enrollment") {
  const router = createRouter({
    routeTree,
    history: createMemoryHistory({
      initialEntries: initialLogicalEntries(`https://tauri.localhost${path}`),
    }),
  });
  render(<RouterProvider router={router} />);
  return router;
}
async function confirmLogin() {
  const button = await screen.findByRole("button", { name: "登录并进入选课" });
  await waitFor(() => expect(button).toBeEnabled());
  fireEvent.click(button);
  fireEvent.click(button);
  fireEvent.click(await screen.findByRole("button", { name: "继续登录" }));
}
beforeEach(() => {
  vi.clearAllMocks();
  restoreEnrollmentIdentity = undefined;
  actions.length = 0;
  auth = "ready";
  snapshot = structuredClone(snapshotFixture);
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  vi.spyOn(window, "scrollTo").mockImplementation(() => {});
  vi.mocked(listen).mockResolvedValue(() => {});
  vi.mocked(invoke).mockImplementation(async (name, args) => {
    if (name === "get_auth_state")
      return { Authenticated: { studentId: "synthetic", name: "演示同学" } };
    if (name !== "enrollment_command") return undefined;
    const a = (args as Record<string, unknown>).action as {
      type: string;
      mode?: "campus" | "webvpn";
    };
    actions.push(a);
    if (a.type === "cacheSnapshot" || a.type === "snapshot")
      return { ...snapshot, loggedIn: auth === "ready" };
    if (a.type === "live") return undefined;
    if (a.type === "cache")
      return {
        context: snapshot.context,
        courses: snapshot.courses,
        total: snapshot.courses.length,
        complete: true,
        updatedAt: snapshot.updatedAt,
        cachedPages: 1,
        query: (a as { query?: Snapshot["query"] }).query ?? snapshot.query,
        coverage: "partial",
      };
    if (a.type === "session")
      return { status: auth, snapshot: { ...snapshot, loggedIn: auth === "ready" } };
    if (a.type === "captchaPrepare") {
      auth = "ready";
      return { status: "authenticated", snapshot: { ...snapshot, loggedIn: true } };
    }
    if (a.type === "volunteerRanks") return [1, 3];
    if (a.type === "options") return { batches: [], campuses: [] };
    if (a.type === "probe")
      return [
        { mode: "campus", latency: 10, needs2fa: false, message: "" },
        { mode: "webvpn", latency: null, needs2fa: true, message: "需2FA验证" },
      ];
    if (a.type === "mode") snapshot = { ...snapshot, mode: a.mode!, loggedIn: false };
    return snapshot;
  });
});
afterEach(async () => {
  if (restoreEnrollmentIdentity) await act(async () => restoreEnrollmentIdentity?.());
  restoreEnrollmentIdentity = undefined;
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});
it("uses the existing arrow header and keeps authentication out of the catalog", async () => {
  mount();
  await screen.findByRole("heading", { name: "选课大厅" });
  expect(await screen.findByRole("button", { name: "返回上一页" })).toHaveAttribute(
    "data-webview-navigation",
  );
  await screen.findByText("中国历史与文化");
  expect(screen.queryByRole("button", { name: "校内访问" })).toBeNull();
  expect(screen.queryByText("连接学校选课系统")).toBeNull();
});
it("opens functional child pages and replaces sibling navigation", async () => {
  const router = mount();
  await screen.findByText("中国历史与文化");
  const initial = router.history.length;
  fireEvent.click(screen.getByRole("button", { name: "抢课助手" }));
  await screen.findByRole("heading", { name: "抢课助手" });
  expect(router.history.length).toBe(initial + 1);
  await waitFor(() => expect(screen.queryByLabelText("搜索课程")).toBeNull());
  fireEvent.click(screen.getByRole("button", { name: "选课设置" }));
  await screen.findByText("新任务默认配置");
  expect(router.history.length).toBe(initial + 1);
  fireEvent.click(screen.getByRole("button", { name: "返回选课" }));
  await waitFor(() =>
    expect(router.state.location.pathname.replace(/\/$/, "")).toBe("/study/enrollment"),
  );
  expect(
    vi
      .mocked(invoke)
      .mock.calls.some(
        ([, args]) =>
          ((args as Record<string, unknown>)?.action as { type?: string })?.type === "control",
      ),
  ).toBe(false);
});
it("uses the selected course category and keyword when comparing sections", async () => {
  snapshot.stage = "direct";
  snapshot.selected = [
    { ...snapshot.courses[0], id: "selected", name: "测试体育课", code: "TY101", category: "TYKC" },
  ];
  const router = mount("/study/enrollment/selected");
  await screen.findByText("测试体育课");
  fireEvent.click(await screen.findByRole("button", { name: "比较换班" }));
  await waitFor(() => expect(router.state.location.searchStr).toContain("category=TYKC"));
  expect(screen.queryByText("中国历史与文化")).not.toBeInTheDocument();
  await waitFor(() =>
    expect(
      actions.some(
        (action) =>
          action.type === "refresh" &&
          (action.query as Snapshot["query"])?.category === "TYKC" &&
          (action.query as Snapshot["query"])?.keyword === "TY101",
      ),
    ).toBe(true),
  );
});
it("asks for a catalog when the selected course category is unavailable", async () => {
  snapshot.stage = "direct";
  snapshot.selected = [
    { ...snapshot.courses[0], id: "selected", name: "类别未知课程", category: "" },
  ];
  mount("/study/enrollment/selected");
  await screen.findByText("类别未知课程");
  fireEvent.click(await screen.findByRole("button", { name: "比较换班" }));
  expect(
    await screen.findByText("已选课程类别未知。请选择课程目录后查找可换教学班。"),
  ).toBeInTheDocument();
  expect(screen.queryByText(snapshot.courses[0].name)).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "选课" })).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: "查找课程" })).toBeDisabled();
  expect(actions.some((action) => action.type === "refresh")).toBe(false);
});
it("shows comparison courses only when the loaded directory and keyword match", async () => {
  const comparisonCourse = {
    ...snapshot.courses[0],
    id: "comparison-course",
    name: "比较课程班",
    code: "TY101",
    category: "TYKC",
  };
  snapshot.query = { category: "TYKC", keyword: "TY101", page: 0 };
  snapshot.courses = [comparisonCourse];
  mount("/study/enrollment?category=TYKC&keyword=TY101");
  expect(await screen.findByText("比较课程班")).toBeInTheDocument();
});
it("disables discarding a volunteer draft in a read-only historical batch", async () => {
  snapshot.stage = "preselect";
  snapshot.manualBatch = true;
  snapshot.closed = true;
  snapshot.plan = {
    draft: {
      baseline: [],
      choices: [{ ...snapshot.courses[0], rank: 1 }],
    },
    reserve: snapshot.plan?.reserve ?? [],
    pending: snapshot.plan?.pending ?? null,
    day: snapshot.plan?.day ?? "",
    operations: snapshot.plan?.operations ?? {},
  };
  mount();
  expect(await screen.findByRole("button", { name: "放弃更改" })).toBeDisabled();
});
it("migrates legacy tab links without stacking an extra route", async () => {
  const router = mount("/study/enrollment?tab=tasks&keyword=CS101");
  await screen.findByRole("heading", { name: "抢课助手" });
  expect(router.state.location.pathname).toBe("/study/enrollment/tasks");
  expect(router.state.location.searchStr).toContain("CS101");
});
it("redirects an invalid session to dedicated login and replaces it after login", async () => {
  auth = "required";
  const router = mount();
  // 会话探测是异步的：布局在拿到结果前先渲染页面内容，随后才 replace 到登录页。
  await screen.findByRole("heading", { name: "登录选课系统" });
  await confirmLogin();
  await screen.findByRole("heading", { name: "选课大厅" });
  expect(router.state.location.pathname.replace(/\/$/, "")).toBe("/study/enrollment");
  fireEvent.click(screen.getByRole("button", { name: "返回上一页" }));
  await waitFor(() => expect(router.state.location.pathname).toBe("/study"));
});
it("asks for confirmation before opening dedicated 2FA from the login access card", async () => {
  auth = "required";
  mount("/study/enrollment/login");
  await screen.findByText("需2FA验证");
  fireEvent.click(screen.getByRole("radio", { name: "WebVPN访问" }));
  expect(await screen.findByRole("heading", { name: "需要 WebVPN 认证" })).toBeInTheDocument();
  expect(
    vi.mocked(invoke).mock.calls.filter(([name]) => name === "open_webvpn_portal"),
  ).toHaveLength(0);
  fireEvent.click(screen.getByRole("button", { name: "打开认证窗口" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("open_webvpn_portal", { target: null }));
});
it("waits for session verification before prompting for WebVPN authentication", async () => {
  auth = "ready";
  snapshot.mode = "webvpn";
  const original = vi.mocked(invoke).getMockImplementation()!;
  let resolveSession!: (value: { status: string; snapshot: Snapshot }) => void;
  const session = new Promise<{ status: string; snapshot: Snapshot }>((resolve) => {
    resolveSession = resolve;
  });
  vi.mocked(invoke).mockImplementation((name, args) => {
    if (
      name === "enrollment_command" &&
      ((args as Record<string, unknown>).action as { type: string }).type === "session"
    ) {
      actions.push({ type: "session" });
      return session;
    }
    return original(name, args);
  });
  mount();
  await screen.findByRole("heading", { name: "选课大厅" });
  await waitFor(() => expect(actions.some((action) => action.type === "session")).toBe(true));
  expect(actions.some((action) => action.type === "probe")).toBe(false);
  expect(screen.queryByRole("heading", { name: "需要 WebVPN 认证" })).toBeNull();

  await act(async () =>
    resolveSession({ status: "ready", snapshot: { ...snapshot, loggedIn: true } }),
  );
  expect(await screen.findByRole("heading", { name: "需要 WebVPN 认证" })).toBeInTheDocument();
});
it("checks the shared session before enabling login or probing access modes", async () => {
  auth = "required";
  const original = vi.mocked(invoke).getMockImplementation()!;
  let resolveSession!: (value: { status: string }) => void;
  const session = new Promise<{ status: string }>((resolve) => {
    resolveSession = resolve;
  });
  vi.mocked(invoke).mockImplementation((name, args) => {
    if (
      name === "enrollment_command" &&
      ((args as Record<string, unknown>).action as { type: string }).type === "session"
    ) {
      actions.push({ type: "session" });
      return session;
    }
    return original(name, args);
  });
  mount("/study/enrollment/login");
  const checking = await screen.findByRole("button", { name: "正在检查已有会话…" });
  expect(checking).toBeDisabled();
  expect(actions.some((action) => action.type === "probe")).toBe(false);

  await act(async () => resolveSession({ status: "required" }));
  const login = await screen.findByRole("button", { name: "登录并进入选课" });
  await waitFor(() => expect(login).toBeEnabled());
  await waitFor(() => expect(actions.some((action) => action.type === "probe")).toBe(true));
  expect(actions.findIndex((action) => action.type === "session")).toBeLessThan(
    actions.findIndex((action) => action.type === "probe"),
  );
});
it("rechecks the shared session when the selected access mode changes", async () => {
  auth = "required";
  let resolveSecondSession!: (value: { status: string; snapshot: Snapshot }) => void;
  const secondSession = new Promise<{ status: string; snapshot: Snapshot }>((resolve) => {
    resolveSecondSession = resolve;
  });
  const original = vi.mocked(invoke).getMockImplementation()!;
  let sessionCalls = 0;
  vi.mocked(invoke).mockImplementation((name, args) => {
    if (
      name === "enrollment_command" &&
      ((args as Record<string, unknown>).action as { type: string }).type === "session"
    ) {
      sessionCalls += 1;
      actions.push({ type: "session" });
      return sessionCalls === 1
        ? Promise.resolve({ status: "required", snapshot: { ...snapshot, loggedIn: false } })
        : secondSession;
    }
    return original(name, args);
  });
  mount("/study/enrollment/login");
  await screen.findByText("需2FA验证");
  await waitFor(() => expect(sessionCalls).toBe(1));

  fireEvent.click(screen.getByRole("radio", { name: "WebVPN访问" }));
  await waitFor(() => expect(sessionCalls).toBe(2));
  expect(screen.getByRole("button", { name: "正在检查已有会话…" })).toBeDisabled();

  await act(async () =>
    resolveSecondSession({ status: "required", snapshot: { ...snapshot, loggedIn: false } }),
  );
  await waitFor(() => expect(screen.getByRole("button", { name: "登录并进入选课" })).toBeEnabled());
});
it("ignores a late session result after the account scope changes", async () => {
  auth = "required";
  let onAuthStateChanged: ((event: unknown) => Promise<void> | void) | undefined;
  vi.mocked(listen).mockImplementation(async (event, handler) => {
    if (event === "auth-state-changed")
      onAuthStateChanged = handler as unknown as (event: unknown) => Promise<void> | void;
    return () => {};
  });
  let resolveOldSession!: (value: { status: string; snapshot: Snapshot }) => void;
  const oldSession = new Promise<{ status: string; snapshot: Snapshot }>((resolve) => {
    resolveOldSession = resolve;
  });
  const original = vi.mocked(invoke).getMockImplementation()!;
  const oldSnapshot = structuredClone(snapshot);
  let accountChanged = false;
  let sessionCalls = 0;
  vi.mocked(invoke).mockImplementation((name, args) => {
    if (name === "get_user_data")
      return Promise.resolve({
        studentId: accountChanged ? "new-account" : oldSnapshot.context.student,
      });
    if (
      name === "enrollment_command" &&
      ((args as Record<string, unknown>).action as { type: string }).type === "session"
    ) {
      sessionCalls += 1;
      actions.push({ type: "session" });
      return sessionCalls === 1
        ? oldSession
        : Promise.resolve({ status: "required", snapshot: { ...snapshot, loggedIn: false } });
    }
    return original(name, args);
  });
  const router = mount("/study/enrollment/login?returnTo=/study/enrollment/selected");
  await screen.findByRole("heading", { name: "登录选课系统" });
  await waitFor(() => expect(sessionCalls).toBeGreaterThan(0));
  await waitFor(() => expect(onAuthStateChanged).toBeDefined());
  const oldScopeCalls = sessionCalls;
  restoreEnrollmentIdentity = async () => {
    accountChanged = false;
    snapshot = oldSnapshot;
    await onAuthStateChanged?.({});
  };

  accountChanged = true;
  snapshot = {
    ...snapshot,
    context: { ...snapshot.context, student: "new-account" },
    loggedIn: false,
  };
  await act(async () => onAuthStateChanged?.({}));
  await waitFor(() => expect(sessionCalls).toBeGreaterThan(oldScopeCalls));
  await waitFor(() => expect(screen.getByRole("button", { name: "登录并进入选课" })).toBeEnabled());

  await act(async () =>
    resolveOldSession({ status: "ready", snapshot: { ...oldSnapshot, loggedIn: true } }),
  );
  expect(router.state.location.pathname).toBe("/study/enrollment/login");
});
it("does not auto-switch access mode while a volunteer operation is pending", async () => {
  auth = "required";
  snapshot.mode = "webvpn";
  snapshot.plan = {
    draft: null,
    reserve: [],
    pending: { course: snapshot.courses[0], drop: false },
    day: "",
    operations: {},
  };
  mount("/study/enrollment/login");
  await screen.findByText("需2FA验证");
  await waitFor(() => expect(actions.some((action) => action.type === "probe")).toBe(true));
  expect(actions.some((action) => action.type === "mode")).toBe(false);
});
it("closes login confirmation when the enrollment account scope changes", async () => {
  auth = "required";
  let onAuthStateChanged: ((event: unknown) => Promise<void> | void) | undefined;
  vi.mocked(listen).mockImplementation(async (event, handler) => {
    if (event === "auth-state-changed")
      onAuthStateChanged = handler as unknown as (event: unknown) => Promise<void> | void;
    return () => {};
  });
  const original = vi.mocked(invoke).getMockImplementation()!;
  const oldSnapshot = structuredClone(snapshot);
  const oldStudent = oldSnapshot.context.student;
  let accountChanged = false;
  vi.mocked(invoke).mockImplementation((name, args) => {
    if (name === "get_user_data")
      return Promise.resolve({ studentId: accountChanged ? "new-account" : oldStudent });
    return original(name, args);
  });
  mount("/study/enrollment/login");
  const login = await screen.findByRole("button", { name: "登录并进入选课" });
  await waitFor(() => expect(login).toBeEnabled());
  fireEvent.click(login);
  expect(await screen.findByText("重新登录选课可能使其他已登录端下线。")).toBeInTheDocument();

  await waitFor(() => expect(onAuthStateChanged).toBeDefined());
  restoreEnrollmentIdentity = async () => {
    accountChanged = false;
    snapshot = oldSnapshot;
    await onAuthStateChanged?.({});
  };
  accountChanged = true;
  snapshot = { ...snapshot, context: { ...snapshot.context, student: "new-account" } };
  await act(async () => onAuthStateChanged?.({}));
  await waitFor(() =>
    expect(document.querySelector('m-dialog[headline="确认登录选课"]')).not.toHaveAttribute("open"),
  );
});
it("waits for explicit login confirmation before captcha starts when OCR becomes ready", async () => {
  auth = "required";
  const original = vi.mocked(invoke).getMockImplementation()!;
  let resolveOcr!: (value: {
    status: string;
    revision: string;
    sha256: string;
    bytes: number;
  }) => void;
  const ocrStatus = new Promise<{
    status: string;
    revision: string;
    sha256: string;
    bytes: number;
  }>((resolve) => {
    resolveOcr = resolve;
  });
  vi.mocked(invoke).mockImplementation((name, args) => {
    if (name === "get_ocr_model_status") return ocrStatus;
    return original(name, args);
  });
  mount("/study/enrollment/login");
  const login = await screen.findByRole("button", { name: "登录并进入选课" });
  await waitFor(() => expect(login).toBeEnabled());
  fireEvent.click(login);
  expect(await screen.findByText("重新登录选课可能使其他已登录端下线。")).toBeInTheDocument();

  await act(async () => resolveOcr({ status: "ready", revision: "test", sha256: "", bytes: 0 }));
  expect(screen.queryByLabelText("点选验证码")).toBeNull();
  expect(actions.some((action) => action.type === "captchaPrepare")).toBe(false);

  fireEvent.click(screen.getByRole("button", { name: "继续登录" }));
  await waitFor(() =>
    expect(actions.some((action) => action.type === "captchaPrepare")).toBe(true),
  );
});
it("shows waitingForPeer inline and retries the current session flow", async () => {
  auth = "required";
  snapshot.loggedIn = false;
  snapshot.authentication = "expired";
  const original = vi.mocked(invoke).getMockImplementation()!;
  let sessionCalls = 0;
  vi.mocked(invoke).mockImplementation((name, args) => {
    if (
      name === "enrollment_command" &&
      ((args as Record<string, unknown>).action as { type: string }).type === "session"
    ) {
      sessionCalls += 1;
      actions.push({ type: "session" });
      return Promise.resolve(
        sessionCalls < 3
          ? {
              status: "waitingForPeer",
              message: "正在等待其他设备返回会话",
              snapshot: { ...snapshot, loggedIn: false, authentication: "expired" },
            }
          : { status: "required", snapshot: { ...snapshot, loggedIn: false } },
      );
    }
    return original(name, args);
  });
  mount("/study/enrollment/login");
  expect(await screen.findByText("正在等待其他设备返回会话")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "等待共享会话" })).toBeDisabled();
  const webvpn = screen.getByRole("radio", { name: "WebVPN访问" });
  expect(webvpn).toHaveAttribute("aria-disabled", "false");
  fireEvent.click(webvpn);
  expect(await screen.findByRole("heading", { name: "需要 WebVPN 认证" })).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "稍后再说" }));
  await waitFor(() =>
    expect(screen.queryByRole("heading", { name: "需要 WebVPN 认证" })).toBeNull(),
  );

  fireEvent.click(screen.getByRole("button", { name: "重新检查会话" }));
  const login = await screen.findByRole("button", { name: "登录并进入选课" });
  await waitFor(() => expect(login).toBeEnabled());
  expect(sessionCalls).toBe(3);
});
it.each(["waitingForPeer", "checking"])(
  "enters selection from the live lease while %s",
  async (status) => {
    auth = "required";
    snapshot.loggedIn = false;
    snapshot.authentication = "expired";
    const original = vi.mocked(invoke).getMockImplementation()!;
    let enrollmentChannel:
      | { onmessage: ((event: { type: string; data: Snapshot }) => void) | null }
      | undefined;
    vi.mocked(invoke).mockImplementation((name, args) => {
      if (name === "subscribe_enrollment_state") {
        enrollmentChannel = (
          args as {
            channel: { onmessage: ((event: { type: string; data: Snapshot }) => void) | null };
          }
        ).channel;
        return Promise.resolve(undefined);
      }
      if (
        name === "enrollment_command" &&
        ((args as Record<string, unknown>).action as { type: string }).type === "session"
      ) {
        actions.push({ type: "session" });
        if (status === "checking") return new Promise(() => {});
        return Promise.resolve({
          status,
          message: "正在等待其他设备返回会话",
          snapshot: { ...snapshot, loggedIn: false, authentication: "expired" },
        });
      }
      return original(name, args);
    });
    const router = mount("/study/enrollment/login?returnTo=/study/enrollment/selected");
    await waitFor(() => expect(actions).toContainEqual({ type: "session" }));
    if (status === "waitingForPeer") {
      expect(await screen.findByText("正在等待其他设备返回会话")).toBeInTheDocument();
    }
    await waitFor(() => expect(enrollmentChannel).toBeDefined());
    await waitFor(() => expect(actions).toContainEqual({ type: "live", active: true }));

    await act(async () =>
      enrollmentChannel?.onmessage?.({
        type: "snapshot",
        data: {
          ...snapshot,
          loggedIn: true,
          authentication: "authenticated",
          admission: "unchecked",
        },
      }),
    );
    expect(await screen.findByText("正在确认个人选课准入")).toBeInTheDocument();
    expect(screen.queryByText("登录成功，当前暂不可选课")).toBeNull();

    await act(async () =>
      enrollmentChannel?.onmessage?.({
        type: "snapshot",
        data: { ...snapshot, loggedIn: true, authentication: "authenticated", admission: "ready" },
      }),
    );
    await waitFor(() => expect(router.state.location.pathname).toBe("/study/enrollment/selected"));
    await waitFor(() => expect(screen.queryByText("正在等待其他设备返回会话")).toBeNull());
  },
);
it("clears the peer wait banner when a live session arrives and ignores late waiting", async () => {
  auth = "required";
  snapshot.loggedIn = false;
  snapshot.authentication = "expired";
  const original = vi.mocked(invoke).getMockImplementation()!;
  let enrollmentChannel:
    | { onmessage: ((event: { type: string; data: Snapshot }) => void) | null }
    | undefined;
  let resolveLateSession!: (value: {
    status: string;
    message?: string;
    snapshot: Snapshot;
  }) => void;
  const lateSession = new Promise<{ status: string; message?: string; snapshot: Snapshot }>(
    (resolve) => {
      resolveLateSession = resolve;
    },
  );
  let sessionCalls = 0;
  vi.mocked(invoke).mockImplementation((name, args) => {
    if (name === "subscribe_enrollment_state") {
      enrollmentChannel = (
        args as {
          channel: { onmessage: ((event: { type: string; data: Snapshot }) => void) | null };
        }
      ).channel;
      return Promise.resolve(undefined);
    }
    if (
      name === "enrollment_command" &&
      ((args as Record<string, unknown>).action as { type: string }).type === "session"
    ) {
      sessionCalls += 1;
      actions.push({ type: "session" });
      return sessionCalls === 1
        ? Promise.resolve({
            status: "waitingForPeer",
            message: "正在等待其他设备返回会话",
            snapshot: { ...snapshot, loggedIn: false, authentication: "expired" },
          })
        : lateSession;
    }
    return original(name, args);
  });
  mount();
  expect(await screen.findByText("正在等待其他设备返回会话")).toBeInTheDocument();
  await waitFor(() => expect(enrollmentChannel).toBeDefined());
  fireEvent.click(screen.getByRole("button", { name: "重新检查会话" }));
  await waitFor(() => expect(sessionCalls).toBe(2));

  await act(async () =>
    enrollmentChannel?.onmessage?.({
      type: "snapshot",
      data: {
        ...snapshot,
        loggedIn: true,
        authentication: "authenticated",
        admission: "ready",
      },
    }),
  );
  await waitFor(() => expect(screen.queryByText("正在等待其他设备返回会话")).toBeNull());
  await act(async () =>
    resolveLateSession({
      status: "waitingForPeer",
      message: "旧的等待结果",
      snapshot: { ...snapshot, loggedIn: false, authentication: "expired" },
    }),
  );
  expect(screen.queryByText("旧的等待结果")).toBeNull();
  expect(screen.getByRole("heading", { name: "选课大厅" })).toBeInTheDocument();
});
it("renders a separate timetable with a week control", async () => {
  mount("/study/enrollment/timetable");
  await screen.findByRole("region", { name: "选课期间课表" });
  for (const day of "一二三四五六日")
    expect(screen.getAllByText("周" + day)[0]).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: /操作系统/ }));
  expect(await screen.findByText(/粤海校区教学楼/)).toBeInTheDocument();
  expect(hostOf(screen.getByRole("combobox", { name: "显示周次" }))).toBeInTheDocument();
  expect(screen.queryByText("搜索课程")).toBeNull();
});
it("pins without modifying the execution queue", async () => {
  mount();
  fireEvent.click(await screen.findByRole("button", { name: "置顶 中国历史与文化" }));
  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("enrollment_command", {
      action: { type: "pin", id: "class-new", pinned: true },
    }),
  );
});

it("shows conflicting academic credits instead of silently selecting one record", async () => {
  mount();
  await screen.findByText("中国历史与文化");
  expect(screen.getByText("1、4 学分")).toBeInTheDocument();
  expect(screen.getByText("学业记录有差异")).toBeInTheDocument();
});

it("shows cached courses while session verification is pending", async () => {
  const original = vi.mocked(invoke).getMockImplementation()!;
  vi.mocked(invoke).mockImplementation((name, args) => {
    if (
      name === "enrollment_command" &&
      ((args as Record<string, unknown>).action as { type: string }).type === "session"
    )
      return new Promise(() => {});
    return original(name, args);
  });
  mount();
  expect(await screen.findByText("中国历史与文化")).toBeInTheDocument();
  expect(screen.getByText(/验证会话中/)).toBeInTheDocument();
});

it("keeps a successful but restricted login separate from captcha failure", async () => {
  auth = "required";
  const original = vi.mocked(invoke).getMockImplementation()!;
  vi.mocked(invoke).mockImplementation((name, args) => {
    if (
      name === "enrollment_command" &&
      ((args as Record<string, unknown>).action as { type: string }).type === "captchaPrepare"
    )
      return Promise.resolve({
        status: "authenticated",
        snapshot: {
          ...snapshot,
          loggedIn: true,
          authentication: "authenticated",
          admission: "restricted",
          admissionMessage: "抱歉,未评教,学籍信息不对,无法选课!",
        },
      });
    return original(name, args);
  });
  const router = mount("/study/enrollment/login");
  // 等初始访问方式探测落定，避免其后续快照覆盖本次登录返回的受限状态。
  await screen.findByText("需2FA验证");
  await confirmLogin();
  await screen.findByText("登录成功，当前暂不可选课");
  expect(screen.getByText("抱歉,未评教,学籍信息不对,无法选课!")).toBeInTheDocument();
  expect(screen.queryByLabelText("点选验证码")).toBeNull();
  expect(router.state.location.pathname).toBe("/study/enrollment/login");
  expect(
    vi
      .mocked(invoke)
      .mock.calls.filter(
        ([name, args]) =>
          name === "enrollment_command" &&
          ((args as Record<string, unknown>).action as { type: string }).type === "captchaPrepare",
      ),
  ).toHaveLength(1);
});
it("reads and navigates cache without any enrollment network commands", async () => {
  auth = "required";
  const router = mount("/study/enrollment?view=cache");
  await screen.findByText("中国历史与文化");
  expect(screen.getByRole("button", { name: "检索缓存" })).toBeInTheDocument();
  expect(
    screen.getAllByRole("button", { name: "选课" }).every((b) => (b as HTMLButtonElement).disabled),
  ).toBe(true);
  fireEvent.click(screen.getByRole("button", { name: "抢课助手" }));
  await screen.findByRole("heading", { name: "抢课助手" });
  expect(router.state.location.searchStr).toContain("view=cache");
  expect(screen.getByRole("button", { name: "开始 / 继续" })).toBeDisabled();
  const calls = vi
    .mocked(invoke)
    .mock.calls.filter(([name]) => name === "enrollment_command")
    .map(([, args]) => ((args as Record<string, unknown>).action as { type: string }).type);
  expect(calls.every((type) => ["cacheSnapshot", "cache"].includes(type))).toBe(true);
});
it("activates the entire radio card once when its blank area is clicked", async () => {
  auth = "required";
  mount("/study/enrollment/login");
  const radio = await screen.findByRole("radio", { name: "WebVPN访问" });
  await screen.findByText("需2FA验证");
  fireEvent.click(radio.closest("label")!);
  fireEvent.click(await screen.findByRole("button", { name: "打开认证窗口" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("open_webvpn_portal", { target: null }));
  expect(
    vi
      .mocked(invoke)
      .mock.calls.filter(
        ([name, args]) =>
          name === "enrollment_command" &&
          ((args as Record<string, unknown>).action as { type: string }).type === "mode",
      ),
  ).toHaveLength(1);
  expect(
    vi.mocked(invoke).mock.calls.filter(([name]) => name === "open_webvpn_portal"),
  ).toHaveLength(1);
});

it("reopens 2FA once from the selected card latency without resetting its mode", async () => {
  auth = "required";
  mount("/study/enrollment/login");
  const radio = await screen.findByRole("radio", { name: "WebVPN访问" });
  await screen.findByText("需2FA验证");
  fireEvent.click(radio.closest("label")!);
  await waitFor(() => expect(radio).toBeChecked());
  fireEvent.click(await screen.findByRole("button", { name: "打开认证窗口" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("open_webvpn_portal", { target: null }));
  vi.mocked(invoke).mockClear();
  fireEvent.click(screen.getByText("需2FA验证"));
  fireEvent.click(await screen.findByRole("button", { name: "打开认证窗口" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("open_webvpn_portal", { target: null }));
  expect(
    vi.mocked(invoke).mock.calls.filter(([name]) => name === "open_webvpn_portal"),
  ).toHaveLength(1);
  expect(
    vi
      .mocked(invoke)
      .mock.calls.filter(
        ([name, args]) =>
          name === "enrollment_command" &&
          ((args as Record<string, unknown>).action as { type: string }).type === "mode",
      ),
  ).toHaveLength(0);
});

it("never renders a standalone zero through repeated login requests", async () => {
  auth = "required";
  const original = vi.mocked(invoke).getMockImplementation()!;
  vi.mocked(invoke).mockImplementation((name, args) => {
    if (
      name === "enrollment_command" &&
      ((args as Record<string, unknown>).action as { type: string }).type === "captchaPrepare"
    )
      return Promise.reject("学校暂不可用");
    return original(name, args);
  });
  mount("/study/enrollment/login");
  const button = await screen.findByRole("button", { name: "登录并进入选课" });
  const hasZero = () => {
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    while (walker.nextNode())
      if (
        walker.currentNode.textContent?.trim() === "0" &&
        !walker.currentNode.parentElement?.closest('[aria-label="验证码重试次数"]')
      )
        return true;
    return false;
  };
  expect(hasZero()).toBe(false);
  await waitFor(() => expect(button).toBeEnabled());
  fireEvent.click(button);
  fireEvent.click(button);
  fireEvent.click(await screen.findByRole("button", { name: "继续登录" }));
  await screen.findByText("学校暂不可用");
  expect(hasZero()).toBe(false);
});

it("does not prompt for WebVPN authentication when the session does not need 2FA", async () => {
  auth = "required";
  const original = vi.mocked(invoke).getMockImplementation()!;
  vi.mocked(invoke).mockImplementation(async (name, args) => {
    if (
      name === "enrollment_command" &&
      ((args as Record<string, unknown>).action as { type: string }).type === "probe"
    )
      return [
        { mode: "campus", latency: 10, needs2fa: false, message: "" },
        { mode: "webvpn", latency: 30, needs2fa: false, message: "" },
      ];
    return original(name, args);
  });
  mount("/study/enrollment/login");
  await screen.findByText("30 ms");
  fireEvent.click(screen.getByRole("radio", { name: "WebVPN访问" }));
  await waitFor(() =>
    expect(
      vi.mocked(invoke).mock.calls.filter(([name]) => name === "open_webvpn_portal"),
    ).toHaveLength(0),
  );
  expect(screen.queryByRole("heading", { name: "需要 WebVPN 认证" })).not.toBeInTheDocument();
});

it("sends confirmed when dropping a selected course", async () => {
  mount("/study/enrollment/selected");
  fireEvent.click(await screen.findByRole("button", { name: "退课" }));
  fireEvent.click(await screen.findByRole("button", { name: "确认退课" }));
  await waitFor(() =>
    expect(actions).toContainEqual({
      type: "drop",
      course: snapshot.selected[0],
      confirmed: true,
    }),
  );
});

it("tracks visible live updates and shows the backend refresh state", async () => {
  snapshot.refreshing = true;
  mount();
  expect(await screen.findByRole("button", { name: "刷新中" })).toBeDisabled();
  await waitFor(() => expect(actions).toContainEqual({ type: "live", active: true }));
  vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
  fireEvent(document, new Event("visibilitychange"));
  expect(actions).toContainEqual({ type: "live", active: false });
});

it("keeps the visible live lease while the authenticated batch initializes", async () => {
  snapshot.admission = "initializing";
  mount();
  await waitFor(() => expect(actions).toContainEqual({ type: "live", active: true }));
});

it("submits ordinary selection once without creating a task", async () => {
  mount();
  await screen.findByText("中国历史与文化");
  fireEvent.click((await screen.findAllByRole("button", { name: "选课" }))[0]);
  expect(screen.queryByText("执行优先级")).toBeNull();
  fireEvent.click(await screen.findByRole("button", { name: "确认选课" }));
  await waitFor(() => expect(actions.some((a) => a.type === "selectOnce")).toBe(true));
  expect(actions.some((a) => a.type === "add")).toBe(false);
});

it("keeps missing ranks empty and edits only a local draft", async () => {
  snapshot.stage = "preselect";
  mount();
  fireEvent.click((await screen.findAllByRole("button", { name: "选择志愿" }))[0]);
  await waitFor(() => expect(screen.queryByText("抢课助手")).toBeNull());
  const third = await screen.findByRole("button", { name: /第 3 志愿/ });
  await waitFor(() => expect(third).toBeEnabled());
  expect(screen.getByRole("button", { name: /第 2 志愿/ })).toBeDisabled();
  fireEvent.click(third);
  fireEvent.click(screen.getByRole("button", { name: "保存草稿" }));
  await waitFor(() =>
    expect(actions).toContainEqual(
      expect.objectContaining({
        type: "saveDraft",
        choices: [expect.objectContaining({ rank: 3 })],
      }),
    ),
  );
  expect(actions.some((a) => ["selectOnce", "applyDraft", "add"].includes(a.type))).toBe(false);
});

it("resets catalog page to the first page when search filters change", async () => {
  mount();
  await screen.findByText("中国历史与文化");
  fireEvent.click(screen.getByRole("button", { name: "下一页" }));
  await waitFor(() =>
    expect(actions.some((a) => a.type === "refresh" && (a.query as any)?.page === 1)).toBe(true),
  );
  fireEvent.click(screen.getAllByRole("button", { name: "查找课程" })[0]);
  await waitFor(() =>
    expect(actions.some((a) => a.type === "refresh" && (a.query as any)?.page === 0)).toBe(true),
  );
});

it("previews a class against the selected timetable without enrolling", async () => {
  mount();
  fireEvent.click(await screen.findByRole("button", { name: /试排 中国历史与文化/ }));
  expect(await screen.findByText(/个时段有冲突/)).toBeInTheDocument();
  expect(
    actions.some((a) => ["selectOnce", "saveDraft", "add", "applyDraft"].includes(a.type)),
  ).toBe(false);
  fireEvent.click(screen.getByRole("button", { name: "返回选课" }));
  fireEvent.click(screen.getByRole("button", { name: "隐藏冲突" }));
  expect(screen.queryByRole("button", { name: /试排 中国历史与文化/ })).toBeNull();
});

it("distinguishes confirmed classes from paused targets outside standard hours", async () => {
  snapshot.tasks = [
    {
      id: "paused",
      course: { ...snapshot.courses[0], schedule: "星期四 12:45-13:20" },
      oldCourse: null,
      threshold: 1,
      group: null,
      priority: 1,
      gear: "low",
      failures: 0,
      phase: "stopped",
      message: "",
      enabled: false,
      pending: null,
      startedAt: null,
    },
  ];
  mount("/study/enrollment/timetable");
  expect(await screen.findByRole("button", { name: /操作系统/ })).toHaveAttribute(
    "data-selection",
    "confirmed",
  );
  expect(screen.getByRole("button", { name: /12:45–13:20.*已暂停/ })).toHaveAttribute(
    "data-selection",
    "expected",
  );
  fireEvent.click(screen.getByRole("button", { name: "隐藏期望课程" }));
  expect(screen.queryByText("已暂停")).toBeNull();
  expect(screen.getByText("操作系统")).toBeInTheDocument();
});

it("filters required classes and independently toggles AI sorting and prompts", async () => {
  const c = snapshot.courses[2];
  c.nature = "必修";
  c.recommended = true;
  c.note = "学校备注：本班需自带教材";
  snapshot.catalogPrefs = {
    scope: "current",
    muted: [],
    ranking: {
      scope: "current",
      batch: snapshot.context.batch,
      entries: [{ id: c.id, teacher: c.teacher, code: c.code, color: "blue", note: "演示建议" }],
    },
  };
  mount();
  const first = () => screen.getByTestId("catalog-courses").querySelector("summary")?.textContent;
  const sort = await screen.findByRole("button", { name: "AI 排序" });
  const hints = screen.getByRole("button", { name: "AI 提示" });
  expect(hints).toHaveAttribute("aria-pressed");
  expect(first()).toContain("中国历史与文化");
  const hintCard = screen.getByRole("group", { name: "AI 提示" });
  const schoolNote = screen.getByText("学校备注：本班需自带教材");
  expect(hintCard.tagName).toBe("M-CARD");
  expect(hintCard).toContainElement(screen.getByText("演示建议"));
  expect(hintCard).not.toContainElement(schoolNote);
  expect(hintCard).not.toContainElement(screen.getAllByText(c.schedule)[0]);
  fireEvent.click(sort);
  expect(first()).toContain(c.name);
  expect(screen.getByText(/演示建议/)).toBeInTheDocument();
  fireEvent.click(hints);
  expect(screen.queryByRole("group", { name: "AI 提示" })).toBeNull();
  expect(screen.queryByText(/演示建议/)).toBeNull();
  expect(schoolNote).toBeInTheDocument();
  expect(sort).toHaveAttribute("aria-pressed");
  fireEvent.click(sort);
  fireEvent.click(screen.getByRole("button", { name: "必修优先" }));
  expect(first()).toContain(c.name);
  fireEvent.click(screen.getByRole("button", { name: "仅看必修" }));
  expect(screen.queryByText("中国历史与文化")).toBeNull();
  expect(screen.getByText(c.name)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "清除筛选" }));
  expect(first()).toContain("中国历史与文化");
});
it("keeps muted groups last and rejects stale external advice", async () => {
  const c = snapshot.courses[0];
  snapshot.catalogPrefs = {
    scope: "current",
    muted: [c],
    ranking: {
      scope: "previous",
      batch: snapshot.context.batch,
      entries: [{ id: c.id, teacher: c.teacher, code: c.code, note: "旧建议" }],
    },
  };
  mount();
  const restore = await screen.findByRole("button", { name: "解除屏蔽" });
  expect(screen.queryByRole("button", { name: "AI 提示" })).toBeNull();
  expect(screen.queryByRole("button", { name: "AI 排序" })).toBeNull();
  const rows = screen.getByTestId("catalog-courses").querySelectorAll("summary");
  expect(rows[rows.length - 1]).toHaveTextContent(c.name);
  fireEvent.click(restore);
  await waitFor(() =>
    expect(actions).toContainEqual({
      type: "muteGroup",
      id: c.id,
      context: snapshot.context,
      muted: false,
    }),
  );
});

it("shows course and class research only for exact review targets", async () => {
  const course = snapshot.courses[0];
  const otherCode = { ...course, id: "class-other-code", code: "GE999", teacher: "李老师" };
  const makeReview = (summary: string, url?: string) => ({
    summary,
    sources: url
      ? [
          { title: "公开来源", url, kind: "official" as const },
          { title: "脚本链接", url: "javascript:alert(1)", kind: "other" as const },
        ]
      : [],
    insufficientEvidence: !url,
  });
  snapshot.courses = [course, otherCode];
  snapshot.catalogPrefs = {
    scope: "research-scope",
    muted: [],
    reviews: {
      groups: {
        GE001: makeReview("GE001 课程内容评价", "https://example.com/course"),
        GE999: makeReview("GE999 课程内容评价"),
      },
      classes: {
        [course.id]: {
          code: course.code,
          teacher: course.teacher,
          review: makeReview("当前教学班评价"),
        },
        [otherCode.id]: {
          code: otherCode.code,
          teacher: "已更换教师",
          review: makeReview("不应显示的旧班评价"),
        },
      },
    },
  };
  mount();
  expect(await screen.findByText("AI 课程评价 · GE001")).toBeInTheDocument();
  expect(screen.getByText("AI 课程评价 · GE999")).toBeInTheDocument();
  const groupCard = screen.getByText("GE001 课程内容评价").closest("m-card");
  const classCard = screen.getByText("AI 教学班评价 · GE001").closest("m-card");
  expect(groupCard).toHaveAttribute("aria-label", "AI 提示");
  expect(classCard).toHaveAttribute("aria-label", "AI 提示");
  expect(classCard).not.toBe(groupCard);
  expect(classCard).toContainElement(screen.getByText("当前教学班评价"));
  expect(screen.queryByText("不应显示的旧班评价")).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: "AI 提示" })).toHaveAttribute("aria-pressed");
  expect(screen.queryByRole("button", { name: "AI 排序" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "打开来源：脚本链接" })).not.toBeInTheDocument();
  const source = screen.getByRole("button", { name: "打开来源：公开来源" });
  expect(openPublicUrl).not.toHaveBeenCalled();
  fireEvent.click(source);
  await waitFor(() => expect(openPublicUrl).toHaveBeenCalledWith("https://example.com/course"));
  fireEvent.click(screen.getByRole("button", { name: "AI 提示" }));
  expect(screen.queryByText("GE001 课程内容评价")).not.toBeInTheDocument();
  expect(screen.getByText(/AI 课程评价 · GE001/)).toBeInTheDocument();
});

it("does not make AI prompts available for unrelated or stale reviews", async () => {
  const course = snapshot.courses[0];
  snapshot.catalogPrefs = {
    scope: "current",
    muted: [],
    reviews: {
      groups: {
        OLD001: {
          summary: "旧课程评价",
          sources: [],
          insufficientEvidence: true,
        },
      },
      classes: {
        [course.id]: {
          code: course.code,
          teacher: "旧教师",
          review: { summary: "旧教学班评价", sources: [], insufficientEvidence: true },
        },
        "missing-class": {
          code: course.code,
          teacher: course.teacher,
          review: { summary: "未知班评价", sources: [], insufficientEvidence: true },
        },
      },
    },
  };
  mount();
  await screen.findByText("中国历史与文化");
  expect(screen.queryByRole("button", { name: "AI 提示" })).not.toBeInTheDocument();
  expect(screen.queryByText("旧课程评价")).not.toBeInTheDocument();
  expect(screen.queryByText("旧教学班评价")).not.toBeInTheDocument();
  expect(screen.queryByText("未知班评价")).not.toBeInTheDocument();
});

it("keeps campus warnings tied to actual teaching campuses when AI prompts are hidden", async () => {
  const course = snapshot.courses[0];
  course.teachingCampuses = [
    { code: "01", name: "粤海校区" },
    { code: "01", name: "丽湖校区" },
  ];
  snapshot.context.campus = "01";
  snapshot.studentCampus = { code: "01", name: "粤海校区" };
  snapshot.catalogPrefs = {
    scope: "current",
    muted: [],
    ranking: {
      scope: "current",
      batch: snapshot.context.batch,
      entries: [{ id: course.id, teacher: course.teacher, code: course.code, note: "AI 建议文本" }],
    },
  };
  mount();
  const warning = await screen.findByRole("note");
  expect(warning).toHaveTextContent("实际授课校区：粤海校区 / 丽湖校区");
  expect(warning).toHaveTextContent("学生默认校区：粤海校区");
  fireEvent.click(screen.getByRole("button", { name: "AI 提示" }));
  expect(screen.queryByText("AI 建议文本")).not.toBeInTheDocument();
  expect(screen.getByRole("note")).toBeInTheDocument();
});

it("does not infer actual teaching campuses from the selected catalog campus", async () => {
  snapshot.studentCampus = { code: "01", name: "粤海校区" };
  snapshot.context.campus = "02";
  snapshot.courses[0].teachingCampuses = [];
  mount();
  await screen.findByText("中国历史与文化");
  expect(screen.queryByRole("note")).not.toBeInTheDocument();
});

it("resets AI display controls to their defaults when the catalog scope changes", async () => {
  const course = snapshot.courses[0];
  snapshot.catalogPrefs = {
    scope: "first-scope",
    muted: [],
    ranking: {
      scope: "first-scope",
      batch: snapshot.context.batch,
      entries: [{ id: course.id, teacher: course.teacher, code: course.code }],
    },
  };
  mount();
  const sort = await screen.findByRole("button", { name: "AI 排序" });
  const hints = screen.getByRole("button", { name: "AI 提示" });
  fireEvent.click(sort);
  fireEvent.click(hints);
  expect(sort).toHaveAttribute("aria-pressed");
  expect(hints).toHaveAttribute("aria-pressed", "false");
  snapshot = {
    ...snapshot,
    catalogPrefs: {
      ...snapshot.catalogPrefs!,
      scope: "second-scope",
      ranking: { ...snapshot.catalogPrefs!.ranking!, scope: "second-scope" },
    },
  };
  fireEvent.click(screen.getByRole("button", { name: "置顶 中国历史与文化" }));
  await waitFor(() => {
    expect(screen.getByRole("button", { name: "AI 排序" })).toHaveAttribute(
      "aria-pressed",
      "false",
    );
    expect(screen.getByRole("button", { name: "AI 提示" })).toHaveAttribute("aria-pressed");
  });
});
