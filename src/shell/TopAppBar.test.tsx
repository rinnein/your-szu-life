/** @vitest-environment jsdom */
import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createMemoryHistory, createRouter, RouterProvider } from "@tanstack/react-router";
import { routeTree } from "../routeTree.gen";
import { initialLogicalEntries } from "../logical-navigation";
import { mockElementRects, mockNavigationLayout } from "../test-layout";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));
vi.mock("@tauri-apps/api/webviewWindow", () => ({
  WebviewWindow: vi.fn(),
  getCurrentWebviewWindow: vi.fn(() => ({
    activityName: vi.fn(() => Promise.resolve("main")),
    onCloseRequested: vi.fn(() => Promise.resolve(() => {})),
    setTitle: vi.fn(() => Promise.resolve()),
  })),
}));

function renderAt(path: string) {
  const history = createMemoryHistory({
    initialEntries: initialLogicalEntries(`https://tauri.localhost${path}`),
  });
  const router = createRouter({ routeTree, history });
  render(<RouterProvider router={router} />);
  return router;
}

beforeEach(() => {
  vi.clearAllMocks();
  mockElementRects({ "adaptive-tabs": 1400 });
  vi.mocked(listen).mockResolvedValue(() => undefined);
  vi.mocked(invoke).mockImplementation(async (command) => {
    if (command === "get_auth_state")
      return { Authenticated: { studentId: "1234567890", name: "测试同学" } };
    if (command === "get_account_profile")
      return {
        studentId: "1234567890",
        campusCardNumber: "123456",
        hasPassword: true,
        name: "测试同学",
      };
    if (command === "get_user_data") return { studentId: "1234567890", name: "测试同学" };
    return undefined;
  });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("TopAppBar", () => {
  it("hides the back button on the home page but keeps it on child pages", async () => {
    renderAt("/");
    expect(await screen.findByRole("heading", { name: "首页" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "返回上一页" })).not.toBeInTheDocument();
    cleanup();

    const router = renderAt("/study/uooc");
    expect(await screen.findByRole("button", { name: "返回上一页" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "返回上一页" }));
    // 嵌套后返回上一级是「学习」页。
    await vi.waitFor(() => expect(router.state.location.pathname).toBe("/study"));
    expect(router.history.canGoBack()).toBe(true);
  });

  it.each(["/study", "/life", "/settings"])(
    "leaves the back button off the top-level %s page",
    async (path) => {
      renderAt(path);

      expect(await screen.findByRole("button", { name: "打开命令面板搜索" })).toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "返回上一页" })).not.toBeInTheDocument();
    },
  );

  it("leaves the scroll state to material instead of pinning it", async () => {
    renderAt("/study");
    await screen.findByRole("button", { name: "打开命令面板搜索" });

    // 不传 no-scroll：material 按 window.scrollY 自行切换已滚动态，
    // 顶栏的吸顶与背景交给 CSS（.top-app-bar / ::part(top-app-bar)）。
    const bar = document.querySelector("m-top-app-bar");
    expect(bar).not.toBeNull();
    expect(bar!.hasAttribute("no-scroll")).toBe(false);
    expect(
      bar!.shadowRoot
        ?.querySelector(".mtrl-top-app-bar")
        ?.classList.contains("mtrl-top-app-bar--scrolled"),
    ).toBe(false);
  });

  it("shows the pin action on desktop child pages only", async () => {
    (window as { __TAURI_INTERNALS__?: object }).__TAURI_INTERNALS__ = {};
    renderAt("/study/uooc");
    expect(await screen.findByRole("button", { name: "固定为独立窗口" })).toBeInTheDocument();
    cleanup();

    // hub 页（无返回键）不出现 pin 按钮。
    renderAt("/study");
    await screen.findByRole("button", { name: "打开命令面板搜索" });
    expect(screen.queryByRole("button", { name: "固定为独立窗口" })).not.toBeInTheDocument();
    delete (window as { __TAURI_INTERNALS__?: object }).__TAURI_INTERNALS__;
  });

  it("opens the command palette from the search action on every page", async () => {
    renderAt("/study");

    const search = await screen.findByRole("button", { name: "打开命令面板搜索" });
    // 命令面板入口不再是首页的独立横条，只出现在顶栏。
    expect(screen.queryByRole("button", { name: /打开命令面板快捷搜索/ })).not.toBeInTheDocument();
    fireEvent.click(search);
    expect(await screen.findByRole("textbox", { name: "命令面板搜索框" })).toBeInTheDocument();
  });
});

/**
 * 顶栏与说明文字是顶栏块里同级的两个节点，页面若把它们放进带 `gap` 的容器，
 * 容器的 gap 会插进两者之间，把本该 8px 的间距顶成几十像素。
 */
describe("顶栏块不被放进带 gap 的容器", () => {
  // `/life/campus-network` 不在列表里：它的网络概览由原生侧注入，
  // jsdom 下页面在渲染前就抛错，没有顶栏可断言。
  const pages = [
    "/",
    "/study",
    "/life",
    "/settings",
    "/study/timetable",
    "/study/oj",
    "/study/uooc",
    "/study/academic",
    "/study/grades",
    "/study/enrollment",
    "/life/campus-payments",
  ];

  // 页面级容器类里自带 gap 的几个（见 src/index.css）。
  const gapContainers = ["settings-page", "oj-page", "electricity-page"];

  it.each(pages)("%s", async (path) => {
    renderAt(path);

    const bar = await vi.waitFor(() => {
      const element = document.querySelector(".top-app-bar");
      if (!element) throw new Error("页面没有渲染顶栏");
      return element;
    });
    const inner = document.querySelector(".page-surface-inner");
    expect(inner).not.toBeNull();

    const offenders: string[] = [];
    for (let node = bar.parentElement; node && node !== inner; node = node.parentElement) {
      for (const name of node.classList) {
        if (name.startsWith("gap-") || gapContainers.includes(name)) {
          offenders.push(`${node.tagName.toLowerCase()}.${name}`);
        }
      }
    }

    expect(offenders).toEqual([]);
    // 顶栏块必须落在页面容器里，否则间距规则无从生效。
    expect(document.querySelector(".page-surface-inner")?.contains(bar)).toBe(true);
  });
});

describe("页面转场", () => {
  it("plays when a page is pushed and when it is popped by back", async () => {
    const router = renderAt("/study");
    const entry = await screen.findByRole("button", { name: /^课表/ });
    expect(document.querySelector(".page-transition")?.getAttribute("data-motion")).toBe("forward");

    fireEvent.click(entry);
    await vi.waitFor(() => expect(router.state.location.pathname).toBe("/study/timetable"));
    expect(await screen.findByRole("heading", { name: "课表" })).toBeInTheDocument();
    expect(document.querySelector(".page-transition")?.getAttribute("data-motion")).toBe("forward");

    fireEvent.click(screen.getByRole("button", { name: "返回上一页" }));
    await vi.waitFor(() => expect(router.state.location.pathname).toBe("/study"));
    expect(await screen.findByRole("heading", { name: "学习" })).toBeInTheDocument();
    expect(document.querySelector(".page-transition")?.getAttribute("data-motion")).toBe("back");
  });

  it("stays off for tab switches inside a single logical page", async () => {
    const router = renderAt("/settings");

    // 设置页的 tab 列表在平台判定完成后才稳定（「后台」是桌面专属 tab），
    // 先等它出现再取节点，避免点到列表重建前的旧节点。
    await screen.findByRole("tab", { name: /后台/ });
    fireEvent.click(screen.getByRole("tab", { name: "网络" }));
    await vi.waitFor(() => expect(router.state.location.href).toContain("tab=network"));
    await vi.waitFor(() =>
      expect(document.querySelector(".page-transition")?.getAttribute("data-motion")).toBe("none"),
    );
  });

  it("plays fade-through when the bottom navigation switches destinations", async () => {
    mockNavigationLayout("bar");
    const router = renderAt("/");

    fireEvent(
      await screen
        .findByRole("heading", { name: "首页" })
        .then(() => document.querySelector("m-navigation-bar") as HTMLElement),
      new CustomEvent("change", { detail: { value: "study" }, bubbles: true, composed: true }),
    );
    await vi.waitFor(() => expect(router.state.location.pathname).toBe("/study"));
    expect(await screen.findByRole("heading", { name: "学习" })).toBeInTheDocument();
    // fade-through 由 motion 直接驱动元素，不写入 `data-motion`。
    expect(document.querySelector(".page-transition")?.getAttribute("data-motion")).toBe("none");
  });
});
