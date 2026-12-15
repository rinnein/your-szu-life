/** @vitest-environment jsdom */

import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import DebugLogPage from "./DebugLogPage";

const navigate = vi.fn();
const listeners = new Map<string, (event: { payload: unknown }) => void>();

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
  Channel: class MockChannel {
    onmessage = null;
  },
}));

vi.mock("@tauri-apps/plugin-opener", () => ({
  revealItemInDir: vi.fn().mockResolvedValue(undefined),
}));

vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));

vi.mock("./logical-navigation", () => ({
  useLogicalNavigation: () => ({
    back: () => navigate({ to: "/" }),
    push: (to: string) => navigate({ to }),
  }),
}));

const mockLogInfo = {
  todayLogPath: "/tmp/app_logs/your-szu-life_2026-10-25.log",
  easytierLogPath: "/tmp/app_logs/your-szu-life-easytier_2026-10-25.log",
  logDir: "/tmp/app_logs",
  totalSizeBytes: 2048,
  fileCount: 2,
  currentLevel: "INFO",
  availableLevels: ["DEBUG", "INFO", "WARN", "ERROR"],
  files: [
    {
      name: "your-szu-life_2026-10-25.log",
      sizeBytes: 1024,
      modifiedMs: 1_757_400_000_000,
    },
    {
      name: "your-szu-life_2026-10-24.log",
      sizeBytes: 1024,
      modifiedMs: 1_757_313_600_000,
    },
  ],
};

const mockMeshInstances = [
  { name: "your-szu-life-public-init", id: "11111111-1111-4111-8111-111111111111" },
  { name: "your-szu-life-mesh", id: "22222222-2222-4222-8222-222222222222" },
];

describe("debug log page", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    listeners.clear();
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === "get_debug_mode") return { enabled: true, logCount: 0 };
      if (command === "get_analytics_settings") return { enabled: true };
      if (command === "save_analytics_settings") {
        return (args as { settings?: { enabled: boolean } })?.settings;
      }
      if (command === "get_log_info") return mockLogInfo;
      if (command === "set_log_level") {
        const { level } = (args ?? {}) as { level: string };
        return level;
      }
      if (command === "clear_debug_logs") return undefined;
      if (command === "set_debug_mode") return { enabled: false, logCount: 0 };
      if (command === "get_mesh_management_rpc") {
        return { enabled: false, address: null, error: null, instances: mockMeshInstances };
      }
      if (command === "set_mesh_management_rpc") {
        const { enabled } = (args ?? {}) as { enabled: boolean };
        return {
          enabled,
          address: enabled ? "127.0.0.1:54231" : null,
          error: null,
          instances: mockMeshInstances,
        };
      }
      return undefined;
    });
    vi.mocked(listen).mockImplementation(async (event, callback) => {
      listeners.set(event, callback as (event: { payload: unknown }) => void);
      return () => listeners.delete(event);
    });
  });
  afterEach(cleanup);

  it("renders disabled state when debug mode is off", async () => {
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "get_debug_mode") return { enabled: false, logCount: 0 };
      return undefined;
    });

    render(<DebugLogPage />);
    expect(await screen.findByText("调试模式未启用")).toBeInTheDocument();
    expect(screen.getByText("在首页连续点击左上角应用图标 5 次即可启用")).toBeInTheDocument();
    // 作为设置页 tab 呈现，不自行跳转。
    expect(navigate).not.toHaveBeenCalled();
  });

  it("loads log overview and opens today log through the backend command", async () => {
    render(<DebugLogPage />);

    expect(await screen.findByText("日志文件概览")).toBeInTheDocument();
    expect(screen.getByText("/tmp/app_logs/your-szu-life_2026-10-25.log")).toBeInTheDocument();
    expect(screen.getByText("/tmp/app_logs")).toBeInTheDocument();
    expect(screen.getByText("2 个历史文件")).toBeInTheDocument();
    expect(screen.getByText("总大小 2.0 KB")).toBeInTheDocument();
    expect(
      screen.getByText("/tmp/app_logs/your-szu-life-easytier_2026-10-25.log"),
    ).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /打开今日日志/ }));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("open_log_file", {
        path: "/tmp/app_logs/your-szu-life_2026-10-25.log",
      });
    });

    // Click "在文件管理器中显示"
    fireEvent.click(screen.getByRole("button", { name: /在文件管理器中显示/ }));
    await waitFor(() => {
      expect(revealItemInDir).toHaveBeenCalledWith("/tmp/app_logs/your-szu-life_2026-10-25.log");
    });
  });

  it("opens the EasyTier log through the backend command", async () => {
    render(<DebugLogPage />);
    await screen.findByText("日志文件概览");

    fireEvent.click(screen.getByRole("button", { name: /打开 EasyTier 日志/ }));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("open_log_file", {
        path: "/tmp/app_logs/your-szu-life-easytier_2026-10-25.log",
      });
    });
  });

  it("toggles the EasyTier management RPC and shows the listen address", async () => {
    render(<DebugLogPage />);
    await screen.findByText("EasyTier 管理 IPC");

    const rpcSwitch = await screen.findByRole("switch", { name: "暴露只读管理 RPC" });
    expect(rpcSwitch).not.toBeChecked();

    fireEvent.change(rpcSwitch, { target: { checked: true } });

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("set_mesh_management_rpc", { enabled: true });
    });
    expect(await screen.findByText(/当前监听：127.0.0.1:54231/)).toBeInTheDocument();
  });

  it("lists running EasyTier instances with their IDs", async () => {
    render(<DebugLogPage />);
    await screen.findByText("EasyTier 管理 IPC");

    expect(await screen.findByText("运行中的实例（2）")).toBeInTheDocument();
    expect(screen.getByText("your-szu-life-public-init")).toBeInTheDocument();
    expect(screen.getByText("11111111-1111-4111-8111-111111111111")).toBeInTheDocument();
    expect(screen.getByText("your-szu-life-mesh")).toBeInTheDocument();
    expect(screen.getByText("22222222-2222-4222-8222-222222222222")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "刷新实例列表" }));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("get_mesh_management_rpc");
    });
  });

  it("switches log level and triggers backend update", async () => {
    render(<DebugLogPage />);
    await screen.findByText("日志文件概览");

    // Click the "DEBUG" radio in the retention level group.
    const debugRadio = screen.getByRole("radio", { name: /DEBUG/ });
    fireEvent.click(debugRadio);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("set_log_level", { level: "DEBUG" });
    });
  });

  it("clears logs and refreshes log info", async () => {
    render(<DebugLogPage />);
    await screen.findByText("日志文件概览");

    // Click "清理日志"
    const clearBtn = screen.getByRole("button", { name: /清理日志/ });
    fireEvent.click(clearBtn);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("clear_debug_logs");
    });
  });

  it("disables debug mode without leaving the settings page", async () => {
    render(<DebugLogPage />);
    await screen.findByText("日志文件概览");

    // Click "关闭调试模式"
    const disableBtn = screen.getByRole("button", { name: /关闭调试模式/ });
    fireEvent.click(disableBtn);

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("set_debug_mode", { enabled: false });
    });
    expect(navigate).not.toHaveBeenCalled();
  });

  it("toggles anonymous analytics and persists the choice", async () => {
    render(<DebugLogPage />);
    await screen.findByText("日志文件概览");

    const analyticsSwitch = await screen.findByRole("switch", { name: "匿名使用统计" });
    expect(analyticsSwitch).toBeChecked();

    fireEvent.change(analyticsSwitch, { target: { checked: false } });

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("save_analytics_settings", {
        settings: { enabled: false },
      });
    });
    expect(analyticsSwitch).not.toBeChecked();
  });

  it("restarts onboarding without resetting settings", async () => {
    render(<DebugLogPage />);
    await screen.findByText("初始化设置");

    fireEvent.click(screen.getByRole("button", { name: /重新开始初始化向导/ }));

    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("restart_onboarding");
    });
    expect(navigate).not.toHaveBeenCalled();
  });

  it("exits demo mode through set_demo_mode and shows the demo banner", async () => {
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "get_debug_mode") return { enabled: true, demoMode: true, logCount: 0 };
      if (command === "get_analytics_settings") return { enabled: true };
      if (command === "get_log_info") return mockLogInfo;
      return undefined;
    });

    render(<DebugLogPage />);
    expect(await screen.findByText("演示模式进行中")).toBeInTheDocument();

    const exitButton = screen.getByRole("button", { name: /退出演示模式/ });
    fireEvent.click(exitButton);
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("set_demo_mode", { enabled: false });
    });
  });
});
