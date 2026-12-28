/** @vitest-environment jsdom */
import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vite-plus/test";
import { invoke } from "@tauri-apps/api/core";
import { mockEnrollmentBatches } from "../demo/fixtures/enrollment";
import { BatchInfo, OnlineUsers } from "./SchoolInfo";

type ChannelMock = { onmessage: ((message: unknown) => void) | null };
const channels: ChannelMock[] = [];

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
  Channel: class MockChannel {
    onmessage = null;
  },
}));
Element.prototype.getAnimations = () => [];

function captureOnlineChannels() {
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === "watch_enrollment_online_users") {
      const channel = (args as { channel?: ChannelMock } | undefined)?.channel;
      if (channel) channels.push(channel);
      return undefined;
    }
    return undefined;
  });
}

beforeEach(() => {
  channels.length = 0;
  vi.clearAllMocks();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.clearAllMocks();
});

it("displays school batch strategy and dates without inferring admission", async () => {
  vi.useFakeTimers({ toFake: ["Date", "setInterval", "clearInterval"] });
  vi.setSystemTime(new Date(2026, 9, 7, 12, 0, 0));
  vi.mocked(invoke).mockResolvedValue({
    dataList: [
      {
        code: "b",
        name: "新生复选",
        typeName: "复选阶段",
        tacticName: "先到先得",
        beginTime: "2026-10-07 16:00",
        endTime: "2026-10-08 16:00",
        active: "1",
      },
    ],
  });
  render(<BatchInfo account="batch-test" mode="campus" />);
  expect(await screen.findByText("策略：先到先得")).toBeVisible();
  expect(screen.getByText("2026-10-07 16:00 — 2026-10-08 16:00")).toBeVisible();
  expect(screen.queryByText("学校未标记当前激活批次")).not.toBeInTheDocument();
  const stage = screen.getByRole("listitem", { name: "新生复选 · 复选阶段" });
  expect(within(stage).getByText("当前激活阶段")).toBeVisible();
  expect(within(stage).getByText("未开始")).toBeVisible();
  expect(within(stage).getByText("抢课")).toBeVisible();
  await act(async () => {
    vi.setSystemTime(new Date(2026, 9, 7, 18, 0, 0));
    vi.advanceTimersByTime(60_000);
  });
  expect(within(stage).getByText("进行中")).toBeVisible();
  await act(async () => {
    vi.setSystemTime(new Date(2026, 9, 9, 0, 0, 0));
    vi.advanceTimersByTime(60_000);
  });
  expect(within(stage).getByText("已结束")).toBeVisible();
  vi.mocked(invoke).mockRejectedValueOnce("网络超时");
  fireEvent.click(screen.getByRole("button", { name: "刷新批次" }));
  expect(await screen.findByText(/显示历史数据/)).toBeVisible();
  expect(screen.getByText("策略：先到先得")).toBeVisible();
});

it("shows all confirmed stages, tactics and windows from the batchInfo API", async () => {
  vi.useFakeTimers({ toFake: ["Date", "setInterval", "clearInterval"] });
  vi.setSystemTime(new Date(2026, 8, 9, 12, 0, 0));
  vi.mocked(invoke).mockResolvedValue({ dataList: mockEnrollmentBatches });
  render(<BatchInfo account="stages-test" mode="campus" />);
  expect(await screen.findByRole("listitem", { name: "复选阶段 · 复选阶段" })).toBeVisible();
  const stages = screen.getAllByRole("listitem");
  expect(stages).toHaveLength(4);
  expect(stages.map((stage) => stage.getAttribute("aria-label"))).toEqual([
    "复选阶段 · 复选阶段",
    "第一次预选课 · 预选阶段",
    "第二次预选课 · 预选阶段",
    "补选阶段 · 补退选",
  ]);
  expect(
    stages.map((stage) => within(stage).getByText(/进行中|未开始|已结束/).textContent),
  ).toEqual(["进行中", "已结束", "已结束", "未开始"]);
  expect(within(stages[0]).getByText("当前激活阶段")).toBeVisible();
  expect(within(stages[0]).getByText("抢课")).toBeVisible();
  expect(within(stages[0]).getByText("2026-09-08 08:00 — 2026-09-10 23:59")).toBeVisible();
  expect(within(stages[1]).getByText("抽签")).toBeVisible();
  expect(within(stages[1]).getByText("2026-09-01 08:00 — 2026-09-03 23:59")).toBeVisible();
  expect(within(stages[2]).getByText("抽签")).toBeVisible();
  expect(within(stages[2]).getByText("2026-09-04 08:00 — 2026-09-06 23:59")).toBeVisible();
  expect(within(stages[3]).getByText("抢课")).toBeVisible();
  expect(within(stages[3]).getByText("2026-09-14 08:00 — 2026-09-16 23:59")).toBeVisible();
  expect(
    vi
      .mocked(invoke)
      .mock.calls.every(
        ([, args]) =>
          ((args as { action?: { type?: string } })?.action?.type ?? "") === "batchInfo",
      ),
  ).toBe(true);
});

it("reports missing stage metadata and times without fabricating them", async () => {
  vi.mocked(invoke).mockResolvedValue({
    dataList: [{ code: "empty", active: 0 }],
  });
  render(<BatchInfo account="missing-test" mode="campus" />);
  const stage = await screen.findByRole("listitem", { name: "未命名批次 · 阶段未提供" });
  expect(within(stage).getByText("时间未提供")).toBeVisible();
  expect(within(stage).queryByText("当前激活阶段")).not.toBeInTheDocument();
  expect(within(stage).getByText("策略：未提供")).toBeVisible();
  expect(within(stage).getByText("开始时间未提供 — 结束时间未提供")).toBeVisible();
  expect(screen.queryByText("学校未标记当前激活批次")).not.toBeInTheDocument();
  expect(screen.queryByText("学校标记了多个当前激活批次")).not.toBeInTheDocument();
  expect(screen.queryByText(/WebVPN/)).not.toBeInTheDocument();
});

it("ignores a late batch result from the previous access mode", async () => {
  let resolve!: (value: unknown) => void;
  vi.mocked(invoke)
    .mockImplementationOnce(
      () =>
        new Promise((r) => {
          resolve = r;
        }),
    )
    .mockResolvedValue({ dataList: [{ name: "VPN批次", active: 1 }] });
  const view = render(<BatchInfo account="switch-test" mode="campus" />);
  view.rerender(<BatchInfo account="switch-test" mode="webvpn" />);
  await screen.findByText(/VPN批次/);
  await act(async () => resolve({ dataList: [{ name: "旧批次", active: 1 }] }));
  expect(screen.queryByText(/旧批次/)).not.toBeInTheDocument();
});

it("renders online users pushed by the backend channel", async () => {
  captureOnlineChannels();
  render(
    <>
      <OnlineUsers account="online-test" mode="campus" />
      <OnlineUsers account="online-test" mode="campus" />
    </>,
  );
  await waitFor(() => expect(channels).toHaveLength(2));
  await act(async () => {
    channels[0]?.onmessage?.({ online: 12, updatedAt: Date.now() });
    channels[1]?.onmessage?.({ online: 12, updatedAt: Date.now() });
  });
  expect(screen.getAllByText(/在线人数：12/)).toHaveLength(2);
});

it("shows unavailable online data without removing other controls", async () => {
  captureOnlineChannels();
  render(
    <>
      <OnlineUsers account="error-test" mode="campus" />
      <button>登录</button>
    </>,
  );
  await waitFor(() => expect(channels).toHaveLength(1));
  await act(async () => {
    channels[0]?.onmessage?.({ error: "超时" });
  });
  await waitFor(() => expect(screen.getByText(/更新失败/)).toBeVisible());
  expect(screen.getByRole("button", { name: "登录" })).toBeEnabled();
});
