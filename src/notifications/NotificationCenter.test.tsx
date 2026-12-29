/** @vitest-environment jsdom */
import "@testing-library/jest-dom/vitest";
import { cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { onAction } from "@tauri-apps/plugin-notification";
import { toast } from "../ui";
import { NotificationCenter, type InAppNotificationPayload } from "./NotificationCenter";

const { nav, router } = vi.hoisted(() => ({
  nav: { push: vi.fn(), replace: vi.fn(), back: vi.fn() },
  router: { state: { location: { pathname: "/" } } },
}));

vi.mock("../logical-navigation", () => ({
  useLogicalNavigation: () => nav,
  isChildDocument: () => false,
}));

vi.mock("@tanstack/react-router", () => ({
  useRouter: () => router,
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));
vi.mock("@tauri-apps/plugin-notification", () => ({ onAction: vi.fn() }));

type NotificationActionEvent = {
  actionId: string;
  inputValue: string | null;
  notification: { actionTypeId?: string; extra?: Record<string, unknown> } | null;
};

describe("NotificationCenter", () => {
  let eventCallback: ((event: { payload: InAppNotificationPayload }) => void) | null = null;
  let actionCallback: ((event: NotificationActionEvent) => void) | null = null;

  beforeEach(() => {
    vi.clearAllMocks();
    (window as any).__TAURI_INTERNALS__ = {};
    router.state.location.pathname = "/";
    eventCallback = null;
    actionCallback = null;

    vi.mocked(invoke).mockResolvedValue(null);
    vi.mocked(listen).mockImplementation(async (eventName: string, cb: any) => {
      if (eventName === "app://in-app-notification") eventCallback = cb;
      return () => undefined;
    });
    vi.mocked(onAction).mockImplementation(async (cb: any) => {
      actionCallback = cb;
      return { unregister: vi.fn() } as any;
    });
    vi.spyOn(toast, "info").mockImplementation(() => "info");
    vi.spyOn(toast, "warning").mockImplementation(() => "warning");
  });

  afterEach(() => {
    cleanup();
    delete (window as any).__TAURI_INTERNALS__;
  });

  async function renderCenter() {
    render(<NotificationCenter />);
    await waitFor(() => {
      expect(eventCallback).not.toBeNull();
      expect(actionCallback).not.toBeNull();
    });
  }

  it("consumes a pending notification activation route on mount", async () => {
    vi.mocked(invoke).mockImplementation(async (command) =>
      command === "take_pending_notification_activation"
        ? "/study/uooc?tab=courses&course=42"
        : null,
    );
    render(<NotificationCenter />);

    await waitFor(() => expect(nav.push).toHaveBeenCalledWith("/study/uooc?tab=courses&course=42"));
  });

  it("shows an info snackbar and navigates from its action", async () => {
    await renderCenter();

    eventCallback!({
      payload: {
        category: "uooc",
        title: "UOOC 测验需要处理",
        body: "计算机网络课程有未完成的测验",
        route: "/study/uooc?tab=courses",
        actionLabel: "查看测验",
      },
    });

    expect(toast.info).toHaveBeenCalledWith(
      "UOOC 测验需要处理",
      expect.objectContaining({
        description: "计算机网络课程有未完成的测验",
        actionLabel: "查看测验",
        onAction: expect.any(Function),
      }),
    );

    const options = vi.mocked(toast.info).mock.calls[0][1] as { onAction: () => void };
    options.onAction();
    expect(nav.push).toHaveBeenCalledWith("/study/uooc?tab=courses");
  });

  it("uses a warning snackbar for the campus network category", async () => {
    await renderCenter();

    eventCallback!({
      payload: {
        category: "campus_network",
        title: "校园网登录失败",
        body: "请检查账号或稍后重试。",
        route: "/life/campus-network",
      },
    });

    expect(toast.warning).toHaveBeenCalledWith(
      "校园网登录失败",
      expect.objectContaining({ actionLabel: "查看" }),
    );
    expect(toast.info).not.toHaveBeenCalled();
  });

  it("shows todo deadline reminders and navigates to the todo item", async () => {
    await renderCenter();

    eventCallback!({
      payload: {
        category: "todo",
        title: "算法测验",
        body: "实验OJ · 距离截止还有 1 小时",
        route: "/study/oj?site=s1&contest=42",
        actionLabel: "查看",
      },
    });

    expect(toast.info).toHaveBeenCalledWith(
      "算法测验",
      expect.objectContaining({
        description: "实验OJ · 距离截止还有 1 小时",
        actionLabel: "查看",
        onAction: expect.any(Function),
      }),
    );
    const options = vi.mocked(toast.info).mock.calls[0][1] as { onAction: () => void };
    options.onAction();
    expect(nav.push).toHaveBeenCalledWith("/study/oj?site=s1&contest=42");
  });

  it("routes notification taps through the payload route", async () => {
    await renderCenter();

    actionCallback!({
      actionId: "tap",
      inputValue: null,
      notification: { extra: { route: "/study/oj?site=s1&contest=42" } },
    });

    expect(nav.push).toHaveBeenCalledWith("/study/oj?site=s1&contest=42");
  });

  it("replaces instead of pushing when the target page is already open", async () => {
    router.state.location.pathname = "/study/uooc";
    await renderCenter();

    actionCallback!({
      actionId: "tap",
      inputValue: null,
      notification: { extra: { uoocCourse: "12345" } },
    });

    expect(nav.replace).toHaveBeenCalledWith("/study/uooc?tab=courses&course=12345");
    expect(nav.push).not.toHaveBeenCalled();
  });

  it("shows warning snackbars for auto check-in failure and UOOC captcha notifications", async () => {
    await renderCenter();

    eventCallback!({
      payload: {
        category: "timetable",
        title: "高等数学 自动签到失败",
        body: "没有为该课程保存签到照片，自动签到已跳过。",
        route: "/study/signin?tab=szu",
        actionLabel: "手动签到",
      },
    });
    expect(toast.warning).toHaveBeenCalledWith(
      "高等数学 自动签到失败",
      expect.objectContaining({ actionLabel: "手动签到" }),
    );

    eventCallback!({
      payload: {
        category: "uooc",
        title: "UOOC 验证码待手动提交",
        body: "计算机网络：请在官网完成验证码并提交。",
        route: "/study/uooc?tab=courses&course=42",
        actionLabel: "查看测验",
      },
    });
    expect(toast.warning).toHaveBeenCalledWith(
      "UOOC 验证码待手动提交",
      expect.objectContaining({ actionLabel: "查看测验" }),
    );
    expect(toast.info).not.toHaveBeenCalled();
  });
});
