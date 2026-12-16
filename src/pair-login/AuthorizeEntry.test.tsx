/** @vitest-environment jsdom */
import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import { listen } from "@tauri-apps/api/event";
import { PairAuthorizeEntry } from "./AuthorizeEntry";
import * as api from "./api";
import { scanQrOnce } from "../qr-scan";
import type { Async } from "../async-state";
import { typeInto } from "../ui/testing";

const auth = vi.hoisted(() => ({
  state: { Authenticated: { name: "测试用户" } } as Record<string, unknown>,
}));

const camera = vi.hoisted(() => ({
  state: { status: "ready", data: true } as Async<boolean>,
}));

const navigation = vi.hoisted(() => ({
  push: vi.fn(),
  back: vi.fn(),
  replace: vi.fn(),
}));

vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));
vi.mock("qrcode.react", () => ({
  QRCodeSVG: ({ value }: { value: string }) => (
    <svg data-testid="pair-qr" data-value={value} aria-hidden="true" />
  ),
}));
vi.mock("../auth", () => ({ useAuth: () => auth }));
vi.mock("../logical-navigation", () => ({ useLogicalNavigation: () => navigation }));
vi.mock("../qr-scan", () => ({
  scanQrOnce: vi.fn(),
  useCameraAvailability: () => camera.state,
  isScanCancelled: (cause: unknown) =>
    typeof cause === "object" && cause !== null && "code" in cause
      ? cause.code === "cancelled"
      : false,
}));
vi.mock("./api", () => ({
  pairLoginClientDial: vi.fn(),
  pairLoginClientWait: vi.fn(),
  pairLoginPreflightCancel: vi.fn(),
}));

const target = "your-szu-life://page/pair-login?ip=10.127.12.34";

beforeEach(() => {
  vi.clearAllMocks();
  auth.state = { Authenticated: { name: "测试用户" } };
  camera.state = { status: "ready", data: true };
  vi.mocked(listen).mockResolvedValue(() => undefined);
  vi.mocked(api.pairLoginClientDial).mockResolvedValue(undefined);
  vi.mocked(api.pairLoginPreflightCancel).mockResolvedValue(undefined);
  vi.mocked(api.pairLoginClientWait).mockResolvedValue({
    role: "client",
    status: "waiting",
    publicInitIp: "10.127.12.34",
    deepLink: target,
    expiresAtMs: 1,
  });
  vi.mocked(scanQrOnce).mockResolvedValue(target);
});

afterEach(cleanup);

describe("PairAuthorizeEntry", () => {
  it("dials a pasted public-init IP or pairing link and opens the authorize page", async () => {
    render(<PairAuthorizeEntry />);

    fireEvent.click(screen.getByRole("button", { name: "开始授权" }));
    const field = await screen.findByLabelText("对方 public-init 内网 IP 或配对链接");
    typeInto(field, target);
    fireEvent.click(screen.getByRole("button", { name: "继续" }));

    await waitFor(() => expect(api.pairLoginClientDial).toHaveBeenCalledWith(target));
    expect(navigation.push).toHaveBeenCalledWith("/pair-login");
  });

  it("scans the QR whenever a camera is available", async () => {
    render(<PairAuthorizeEntry />);

    fireEvent.click(screen.getByRole("button", { name: "开始授权" }));
    fireEvent.click(await screen.findByRole("button", { name: "扫描二维码" }));

    await waitFor(() => expect(scanQrOnce).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(api.pairLoginClientDial).toHaveBeenCalledWith(target));
    expect(navigation.push).toHaveBeenCalledWith("/pair-login");
  });

  it("falls back to pasting when no camera is detected", async () => {
    camera.state = { status: "ready", data: false };
    render(<PairAuthorizeEntry />);

    fireEvent.click(screen.getByRole("button", { name: "开始授权" }));

    expect(
      await screen.findByText("未检测到摄像头，可粘贴 public-init 地址或配对链接。"),
    ).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "扫描二维码" })).not.toBeInTheDocument();
  });

  it("shows the backend error inside the dialog", async () => {
    vi.mocked(api.pairLoginClientDial).mockRejectedValueOnce("地址不在 public-init 网络范围内");
    render(<PairAuthorizeEntry />);

    fireEvent.click(screen.getByRole("button", { name: "开始授权" }));
    const field = await screen.findByLabelText("对方 public-init 内网 IP 或配对链接");
    typeInto(field, "10.128.0.1");
    fireEvent.click(screen.getByRole("button", { name: "继续" }));

    expect(await screen.findByText("地址不在 public-init 网络范围内")).toBeInTheDocument();
    expect(navigation.push).not.toHaveBeenCalled();
  });

  it("waits for a new device using the public-init preflight panel", async () => {
    render(<PairAuthorizeEntry />);

    fireEvent.click(screen.getByRole("button", { name: "等待连接" }));

    await waitFor(() => expect(api.pairLoginClientWait).toHaveBeenCalledTimes(1));
    expect(await screen.findByText("等待新设备连接")).toBeInTheDocument();
    expect(screen.getByText("10.127.12.34")).toBeInTheDocument();
    expect(screen.getByTestId("pair-qr")).toHaveAttribute("data-value", target);

    fireEvent.click(screen.getByRole("button", { name: "取消" }));
    await waitFor(() => expect(api.pairLoginPreflightCancel).toHaveBeenCalledTimes(1));
    expect(await screen.findByText("授权其他设备登录")).toBeInTheDocument();
  });

  it("is disabled when the local device is not signed in", async () => {
    auth.state = { Unauthenticated: null };
    render(<PairAuthorizeEntry />);

    expect(screen.getByRole("button", { name: "开始授权" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "等待连接" })).toBeDisabled();
    expect(screen.getAllByText("需要先在本机完成统一认证。")).toHaveLength(2);
  });
});
