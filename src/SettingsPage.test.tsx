/** @vitest-environment jsdom */
import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import { invoke } from "@tauri-apps/api/core";
import { createMemoryHistory, createRouter, RouterProvider } from "@tanstack/react-router";
import { routeTree } from "./routeTree.gen";
import { listen } from "@tauri-apps/api/event";
import { isAndroidPlatform } from "./os-info";
import type { PermissionState } from "./permissions";
import { mockElementRects } from "./test-layout";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(),
}));

vi.mock("./os-info", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./os-info")>();
  return { ...actual, isAndroidPlatform: vi.fn(async () => false) };
});

const androidPermissionStates: PermissionState[] = [
  { id: "notifications", status: "granted", canRequest: false },
  { id: "promotedNotifications", status: "unsupported", canRequest: false },
  { id: "location", status: "granted", canRequest: false },
  { id: "nearbyWifi", status: "granted", canRequest: false },
  { id: "camera", status: "granted", canRequest: false },
  { id: "installPackages", status: "granted", canRequest: false },
  { id: "exactAlarm", status: "granted", canRequest: false },
  { id: "autoStart", status: "manual", canRequest: false },
  { id: "batteryOptimization", status: "granted", canRequest: false },
];

const desktopPermissionStates: PermissionState[] = [
  { id: "notifications", status: "denied", canRequest: false },
  { id: "camera", status: "granted", canRequest: false },
  { id: "location", status: "manual", canRequest: false },
];

let permissionStates: PermissionState[] = desktopPermissionStates;

function renderRouterApp(initialEntry = "/settings") {
  const history = createMemoryHistory({
    initialEntries: ["/", initialEntry],
  });
  const testRouter = createRouter({ routeTree, history });
  return { ...render(<RouterProvider router={testRouter} />), testRouter };
}

describe("SettingsPage multi-tab and unified local model card", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(isAndroidPlatform).mockResolvedValue(false);
    permissionStates = desktopPermissionStates;
    mockElementRects({ "adaptive-tabs": 2000 });
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    Element.prototype.getAnimations = () => [];
    Element.prototype.scrollIntoView = vi.fn();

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
      if (command === "get_ocr_model_status") {
        return {
          status: "ready",
          revision: "rev",
          sha256: "33b5cd351ee94e73a6bf8fa18c415ed8b819b3ffd342e267c30d8ad8334e34e8",
          bytes: 2294200,
          source: "cache",
        };
      }
      if (command === "get_embedding_model_status") {
        return {
          status: "ready",
          revision: "rev",
          sha256: "15b717c382bcb518ba457b93ea6850ede7f4f1cd8937454aa06972366cd19bcc",
          bytes: 24010842,
          source: "cache",
        };
      }
      if (command === "get_ai_config") {
        return {
          providers: [
            {
              id: "p",
              vendor: "openai",
              name: "Test Provider",
              protocol: "openAiCompatible",
              baseUrl: "https://example.org/v1",
              models: [
                {
                  id: "test-model",
                  name: "Test Model",
                  url: "https://example.org/v1/chat/completions",
                  toolCalling: true,
                  vision: false,
                  maxInputTokens: 119808,
                  maxOutputTokens: 8192,
                },
              ],
              hasKey: true,
              builtin: false,
            },
          ],
          default: { providerId: "p", model: "test-model" },
        };
      }
      if (command === "get_proxy_settings") {
        return {
          mode: "auto",
          protocol: "http",
          host: "",
          port: 8080,
          username: "",
          hasPassword: false,
          campusThroughProxy: false,
        };
      }
      if (command === "get_mesh_status") {
        return {
          enabled: false,
          campusAccess: false,
          running: false,
          deviceId: "device-test",
          deviceName: "测试设备",
          overlayIp: null,
          apiPort: null,
          error: null,
        };
      }
      if (command === "list_mesh_devices") return [];
      if (command === "get_permission_states") return permissionStates;
      if (command === "get_startup_settings") {
        return { autostart: true, silent: false, supported: true };
      }
      if (command === "get_mcp_server_status") {
        return {
          running: true,
          port: 53901,
          preferredPort: 53901,
          endpoint: "http://127.0.0.1:53901/mcp",
        };
      }
      return undefined;
    });
  });

  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("renders the settings tabs and defaults to 个人信息 without privacy storage card", async () => {
    renderRouterApp("/settings");

    // 平台判定是异步的，后台 tab 出现后 tab 列表才稳定；之后都用同步查询，
    // 避免拿到列表重建前的旧节点。
    expect(await screen.findByRole("tab", { name: /后台/ })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: /个人信息/ })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: /外观/ })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: /通知/ })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: /权限/ })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: /网络/ })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: /本地模型/ })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: /AI 配置/ })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: /MCP/ })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: /同步/ })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: /快捷键/ })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: /关于/ })).toBeInTheDocument();
    // 调试是开发者 tab，只在调试模式启用后出现。
    expect(screen.queryByRole("tab", { name: /调试/ })).not.toBeInTheDocument();

    // Default tab shows ProfileForm
    expect(screen.getByText("账户与个人信息")).toBeInTheDocument();
    // 远程授权入口属于个人信息页，不在同步页。
    expect(screen.getByText("授权其他设备登录")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "开始授权" })).toBeInTheDocument();

    // Privacy storage card must NOT be present
    expect(screen.queryByText("隐私信息存储")).not.toBeInTheDocument();
    expect(screen.queryByText("当前使用系统密钥环")).not.toBeInTheDocument();
    expect(invoke).not.toHaveBeenCalledWith("get_credential_storage_status");
  });

  it("shows the permissions tab and page on Android", async () => {
    vi.mocked(isAndroidPlatform).mockResolvedValue(true);
    permissionStates = androidPermissionStates;
    renderRouterApp("/settings?tab=permissions");

    expect(await screen.findByRole("tab", { name: /权限/ })).toBeInTheDocument();
    // 后台 tab 只影响桌面端，Android 不渲染。
    expect(screen.queryByRole("tab", { name: /后台/ })).not.toBeInTheDocument();
    expect(await screen.findByText("需要你授权的权限")).toBeInTheDocument();
    expect(screen.getByText("POST_NOTIFICATIONS")).toBeInTheDocument();
    expect(screen.getByText("后台自启动")).toBeInTheDocument();
    expect(screen.getByText("电池优化白名单")).toBeInTheDocument();
  });

  it("falls back to 个人信息 when ?tab=background is opened on Android", async () => {
    vi.mocked(isAndroidPlatform).mockResolvedValue(true);
    renderRouterApp("/settings?tab=background");

    expect(await screen.findByText("账户与个人信息")).toBeInTheDocument();
    expect(screen.queryByRole("tab", { name: /后台/ })).not.toBeInTheDocument();
  });

  it("switches to 后台 tab and displays BackgroundSettings on desktop", async () => {
    const { testRouter } = renderRouterApp("/settings");

    await screen.findByRole("tab", { name: /后台/ });
    fireEvent.click(screen.getByRole("tab", { name: /后台/ }));

    await waitFor(() => {
      expect(testRouter.state.location.search).toMatchObject({ tab: "background" });
    });

    expect(await screen.findByText("启动与后台")).toBeInTheDocument();
    expect(screen.getByRole("switch", { name: "开机自启" })).toBeInTheDocument();
    expect(screen.getByRole("switch", { name: "静默启动" })).toBeInTheDocument();
  });

  it("shows the permissions page on desktop", async () => {
    renderRouterApp("/settings?tab=permissions");

    await waitFor(() => {
      const tab = screen.queryByRole("tab", { name: /权限/ });
      const dropdown = screen.queryByRole("button", { name: /设置分类：权限/ });
      expect(tab ?? dropdown).toBeInTheDocument();
      if (tab) expect(tab).toHaveAttribute("aria-selected", "true");
    });
    expect(await screen.findByText("需要你授权的权限")).toBeInTheDocument();
    expect(screen.getByText("系统通知设置")).toBeInTheDocument();
    expect(screen.getByText("系统相机隐私设置")).toBeInTheDocument();
    expect(screen.queryByText("POST_NOTIFICATIONS")).not.toBeInTheDocument();
  });

  it("switches to 网络 tab and displays NetworkSettings", async () => {
    const { testRouter } = renderRouterApp("/settings");

    await screen.findByRole("tab", { name: /网络/ });
    fireEvent.click(screen.getByRole("tab", { name: /网络/ }));

    await waitFor(() => {
      expect(testRouter.state.location.search).toMatchObject({ tab: "network" });
    });

    expect(await screen.findByText("代理模式")).toBeInTheDocument();
    expect(screen.getByRole("switch", { name: "校内网也走代理" })).toBeInTheDocument();
  });

  it("switches to 通知 tab and displays NotificationSettings", async () => {
    const { testRouter } = renderRouterApp("/settings");

    await screen.findByRole("tab", { name: /通知/ });
    fireEvent.click(screen.getByRole("tab", { name: /通知/ }));

    await waitFor(() => {
      expect(testRouter.state.location.search).toMatchObject({ tab: "notifications" });
    });

    expect(await screen.findByText("通知分类管理")).toBeInTheDocument();
  });

  it("switches to 本地模型 tab and displays unified models management", async () => {
    const { testRouter } = renderRouterApp("/settings");

    await screen.findByRole("tab", { name: /本地模型/ });
    fireEvent.click(screen.getByRole("tab", { name: /本地模型/ }));

    await waitFor(() => {
      expect(testRouter.state.location.search).toMatchObject({ tab: "models" });
    });

    expect(await screen.findByText("本地离线模型")).toBeInTheDocument();
    expect(screen.getByText("ddddocr")).toBeInTheDocument();
    expect(screen.getByText("BGE-small-zh-v1.5 (量化版)")).toBeInTheDocument();
    expect(screen.getAllByText(/选课系统与在线评测（OJ）验证码离线/).length).toBeGreaterThan(0);
    expect(screen.getAllByText(/UOOC 题库检索与语义相似度计算/).length).toBeGreaterThan(0);
  });

  it("switches to AI配置 tab and displays the provider manager", async () => {
    const { testRouter } = renderRouterApp("/settings");

    await screen.findByRole("tab", { name: /AI 配置/ });
    fireEvent.click(screen.getByRole("tab", { name: /AI 配置/ }));

    await waitFor(() => {
      expect(testRouter.state.location.search).toMatchObject({ tab: "ai" });
    });

    expect(await screen.findByText("模型提供商")).toBeInTheDocument();
    expect((await screen.findAllByText("Test Provider")).length).toBeGreaterThan(0);
  });

  it("switches to MCP tab and displays MCP endpoint and prompt", async () => {
    const { testRouter } = renderRouterApp("/settings");

    await screen.findByRole("tab", { name: /MCP/ });
    fireEvent.click(screen.getByRole("tab", { name: /MCP/ }));

    await waitFor(() => {
      expect(testRouter.state.location.search).toMatchObject({ tab: "mcp" });
    });

    expect(await screen.findByText("本地 MCP 服务状态")).toBeInTheDocument();
    expect(screen.getByText("http://127.0.0.1:53901/mcp")).toBeInTheDocument();
    expect(screen.getByText("指导 AI Agent 安装该 MCP 服务")).toBeInTheDocument();
    expect(screen.getByText("复制安装提示词")).toBeInTheDocument();
  });

  it("switches to 同步 tab and displays SettingsSync", async () => {
    const { testRouter } = renderRouterApp("/settings");

    await screen.findByRole("tab", { name: /同步/ });
    fireEvent.click(screen.getByRole("tab", { name: /同步/ }));

    await waitFor(() => {
      expect(testRouter.state.location.search).toMatchObject({ tab: "sync" });
    });

    expect(await screen.findByText("设备同步")).toBeInTheDocument();
    expect(screen.getByText("网络内的设备")).toBeInTheDocument();
    expect(screen.queryByText("授权其他设备登录")).not.toBeInTheDocument();
  });

  it("switches to 快捷键 tab and displays ShortcutsTable", async () => {
    const { testRouter } = renderRouterApp("/settings");

    await screen.findByRole("tab", { name: /快捷键/ });
    fireEvent.click(screen.getByRole("tab", { name: /快捷键/ }));

    await waitFor(() => {
      expect(testRouter.state.location.search).toMatchObject({ tab: "shortcuts" });
    });

    expect(await screen.findByText("命令面板快捷指令对照表")).toBeInTheDocument();
    expect(screen.getByText("课表")).toBeInTheDocument();
    expect(screen.getByText("OJ首页")).toBeInTheDocument();
    expect(screen.getByText("最近班级测验")).toBeInTheDocument();
    expect(screen.getByText("UOOC任务tab")).toBeInTheDocument();
    expect(screen.getByText("校园网登录页面")).toBeInTheDocument();
    expect(screen.getByText("网费")).toBeInTheDocument();
    expect(screen.getByText("校园卡服务")).toBeInTheDocument();
    expect(screen.getByText("查电量")).toBeInTheDocument();
    expect(screen.getByText("充电费")).toBeInTheDocument();
  });

  it("direct navigation to /settings?focus=ocr opens the 本地模型 tab directly", async () => {
    renderRouterApp("/settings?focus=ocr");

    expect(await screen.findByText("本地离线模型")).toBeInTheDocument();
    expect(screen.getByText("ddddocr")).toBeInTheDocument();
  });

  it("direct navigation to /settings?tab=ai opens the AI配置 tab directly", async () => {
    renderRouterApp("/settings?tab=ai");

    expect(await screen.findByText("模型提供商")).toBeInTheDocument();
  });

  it("opens the about tab directly and renders the app info panel", async () => {
    renderRouterApp("/settings?tab=about");

    // 公共内容快照到达会引起一次重渲染，用 waitFor 反复查询避免拿到被替换的节点。
    await waitFor(() => expect(screen.getByText("泥深 · Your SZU Life")).toBeInTheDocument());
    expect(screen.getByTestId("app-version")).toBeInTheDocument();
  });

  it("shows the diagnostics tab once debug mode is enabled", async () => {
    const original = vi.mocked(invoke).getMockImplementation()!;
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "get_debug_mode") return { enabled: true, logCount: 0 };
      if (command === "get_log_info")
        return {
          todayLogPath: "/tmp/app_logs/today.log",
          logDir: "/tmp/app_logs",
          totalSizeBytes: 1024,
          fileCount: 0,
          currentLevel: "INFO",
          availableLevels: ["DEBUG", "INFO"],
          files: [],
        };
      return original(command);
    });

    renderRouterApp("/settings?tab=debug");

    expect(await screen.findByRole("tab", { name: /调试/ })).toBeInTheDocument();
    expect(await screen.findByText("日志文件概览")).toBeInTheDocument();
  });

  it("移动端展示左上角抽屉按钮并可打开抽屉切换设置项，且不再存在旧版下拉菜单", async () => {
    const { testRouter } = renderRouterApp("/settings");
    await screen.findByRole("heading", { name: "设置" });

    expect(document.querySelector(".settings-tabs-mobile")).toBeNull();
    expect(document.querySelector(".settings-mobile-trigger")).toBeNull();

    const menuButton = screen.getByRole("button", { name: "打开设置目录" });
    expect(menuButton).toBeInTheDocument();

    const drawer = document.querySelector<HTMLElement>("m-drawer");
    expect(drawer).not.toBeNull();
    expect(drawer?.hasAttribute("modal")).toBe(true);

    fireEvent.click(menuButton);
    expect(drawer?.hasAttribute("open")).toBe(true);

    drawer?.dispatchEvent(
      new CustomEvent("change", { detail: { value: "appearance" }, bubbles: true }),
    );
    await waitFor(() => {
      expect(testRouter.state.location.search).toMatchObject({ tab: "appearance" });
    });
    expect(drawer?.hasAttribute("open")).toBe(false);
  });
});
