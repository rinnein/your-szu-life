/** @vitest-environment jsdom */
import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import { useRouter } from "@tanstack/react-router";
import { PairAuthorizePage } from "./AuthorizePage";
import * as api from "./api";
import type { PairClientStatusView, PairPeerView } from "./types";

const navigation = vi.hoisted(() => ({
  back: vi.fn(),
  push: vi.fn(),
  replace: vi.fn(),
}));

vi.mock("@tanstack/react-router", () => ({
  useRouter: vi.fn(),
}));
vi.mock("../logical-navigation", () => ({
  useLogicalNavigation: () => navigation,
  nativeRuntime: () => false,
  isChildDocument: () => false,
}));
vi.mock("../page-back", () => ({
  usePageBackHandler: () => undefined,
}));
vi.mock("./api", () => ({
  pairLoginConnect: vi.fn(),
  pairLoginAuthorize: vi.fn(),
  pairLoginCancel: vi.fn(),
}));

const peer: PairPeerView = {
  code: "A1B2C3",
  device: { name: "Pixel 7", platform: "android", appVersion: "0.18.0" },
};

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(useRouter).mockReturnValue({
    history: { back: vi.fn() },
  } as unknown as ReturnType<typeof useRouter>);
  vi.mocked(api.pairLoginConnect).mockResolvedValue(peer);
  vi.mocked(api.pairLoginAuthorize).mockResolvedValue(undefined);
  vi.mocked(api.pairLoginCancel).mockResolvedValue(undefined);
  navigation.back.mockResolvedValue(undefined);
});

afterEach(cleanup);

describe("PairAuthorizePage", () => {
  it("connects, shows the new device and sends credentials after confirmation", async () => {
    render(<PairAuthorizePage />);

    expect(await screen.findByText("确认授权登录")).toBeInTheDocument();
    expect(screen.getByText("Pixel 7")).toBeInTheDocument();
    expect(screen.getByText(/Android/)).toBeInTheDocument();
    expect(screen.getByText("A1B2C3")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "确认授权" }));

    await waitFor(() => expect(api.pairLoginAuthorize).toHaveBeenCalledTimes(1));
    expect(await screen.findByText("已授权")).toBeInTheDocument();
  });

  it("shows a retry path when the new device cannot be reached", async () => {
    vi.mocked(api.pairLoginConnect)
      .mockRejectedValueOnce("无法连接到新设备，请确认两台设备都能访问互联网后重试")
      .mockResolvedValueOnce(peer);

    render(<PairAuthorizePage />);

    expect(await screen.findByText("授权未完成")).toBeInTheDocument();
    expect(screen.getByText(/无法连接到新设备/)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "重试连接" }));

    expect(await screen.findByText("确认授权登录")).toBeInTheDocument();
    expect(api.pairLoginConnect).toHaveBeenCalledTimes(2);
  });

  it("keeps the connection and offers to resend when authorization fails", async () => {
    vi.mocked(api.pairLoginAuthorize).mockRejectedValueOnce("新设备拒绝了授权（HTTP 409）");

    render(<PairAuthorizePage />);
    expect(await screen.findByText("确认授权登录")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "确认授权" }));

    expect(await screen.findByText("授权未完成")).toBeInTheDocument();
    expect(screen.getByText(/HTTP 409/)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "重新发送" }));
    await waitFor(() => expect(api.pairLoginAuthorize).toHaveBeenCalledTimes(2));
  });

  it("cancels the client session when the user leaves", async () => {
    render(<PairAuthorizePage />);
    await screen.findByText("确认授权登录");

    fireEvent.click(screen.getByRole("button", { name: "取消" }));

    await waitFor(() => expect(api.pairLoginCancel).toHaveBeenCalled());
    expect(navigation.back).toHaveBeenCalled();
  });

  it("shows live EasyTier node matching and connection status", async () => {
    let pushStatus: ((status: PairClientStatusView) => void) | undefined;
    let resolveConnect: ((value: PairPeerView) => void) | undefined;
    vi.mocked(api.pairLoginConnect).mockImplementation(
      (onStatus) =>
        new Promise<PairPeerView>((resolve) => {
          pushStatus = onStatus;
          resolveConnect = resolve;
        }),
    );

    render(<PairAuthorizePage />);
    await waitFor(() => expect(pushStatus).toBeDefined());

    act(() => {
      pushStatus?.({
        stage: "starting",
        nodeReady: false,
        overlayIp: null,
        peers: [],
      });
    });
    expect(screen.getByText("EasyTier 节点状态")).toBeInTheDocument();
    expect(screen.getByText("启动中…")).toBeInTheDocument();
    expect(screen.getByText("等待节点启动")).toBeInTheDocument();
    expect(screen.getByText("连接中…")).toBeInTheDocument();

    act(() => {
      pushStatus?.({
        stage: "matching",
        nodeReady: true,
        overlayIp: "10.126.126.5",
        peers: [
          {
            hostname: "Pixel 7",
            ipv4: "10.126.126.3",
            latencyMs: 12,
            state: "unreachable",
          },
          {
            hostname: "书桌",
            ipv4: "10.126.126.4",
            latencyMs: null,
            state: "discovered",
          },
        ],
      });
    });
    expect(screen.getByText("已就绪 · 10.126.126.5")).toBeInTheDocument();
    expect(screen.getByText("正在匹配 2 个节点")).toBeInTheDocument();
    expect(screen.getByText("Pixel 7")).toBeInTheDocument();
    expect(screen.getByText("10.126.126.3 · 12 ms")).toBeInTheDocument();
    expect(screen.getByText("配对信息探测失败")).toBeInTheDocument();
    expect(screen.queryByText("不可达")).not.toBeInTheDocument();
    expect(screen.getByText("书桌")).toBeInTheDocument();
    expect(screen.getByText("等待匹配")).toBeInTheDocument();

    await act(async () => {
      pushStatus?.({
        stage: "connected",
        nodeReady: true,
        overlayIp: "10.126.126.5",
        peers: [
          {
            hostname: "Pixel 7",
            ipv4: "10.126.126.3",
            latencyMs: 12,
            state: "matched",
          },
        ],
      });
      resolveConnect?.(peer);
    });

    expect(await screen.findByText("确认授权登录")).toBeInTheDocument();
    expect(screen.getAllByText("已连接")).not.toHaveLength(0);
    expect(screen.getByText("已匹配目标设备")).toBeInTheDocument();
    expect(screen.getByText("已匹配")).toBeInTheDocument();
  });

  it("marks the EasyTier status as failed when connecting fails", async () => {
    vi.mocked(api.pairLoginConnect).mockRejectedValue("无法连接到新设备");

    render(<PairAuthorizePage />);

    expect(await screen.findByText("授权未完成")).toBeInTheDocument();
    expect(screen.getByText("未运行")).toBeInTheDocument();
    expect(screen.getByText("未发现节点")).toBeInTheDocument();
    expect(screen.getByText("连接失败")).toBeInTheDocument();
  });
});
