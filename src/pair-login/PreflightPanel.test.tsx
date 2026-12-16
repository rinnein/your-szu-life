/** @vitest-environment jsdom */
import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import { listen } from "@tauri-apps/api/event";
import { PairPreflightPanel, PAIR_PREFLIGHT_EVENT } from "./PreflightPanel";
import * as api from "./api";
import { scanQrOnce } from "../qr-scan";
import type { PairHostView, PairPreflightView } from "./types";

const camera = vi.hoisted(() => ({
  state: { status: "ready", data: true },
}));

vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));
vi.mock("qrcode.react", () => ({
  QRCodeSVG: ({ value }: { value: string }) => (
    <svg data-testid="pair-qr" data-value={value} aria-hidden="true" />
  ),
}));
vi.mock("../qr-scan", () => ({
  scanQrOnce: vi.fn(),
  useCameraAvailability: () => camera.state,
  isScanCancelled: () => false,
}));
vi.mock("./api", () => ({
  pairLoginHostDial: vi.fn(),
  pairLoginClientDial: vi.fn(),
  pairLoginPreflightCancel: vi.fn(),
}));

const hostView: PairHostView = { status: "waiting", code: "A1B2C3", expiresAtMs: 1 };

const hostPreflight: PairPreflightView = {
  role: "host",
  status: "waiting",
  publicInitIp: "10.127.12.34",
  deepLink: "your-szu-life://page/pair-login?ip=10.127.12.34",
  expiresAtMs: 1,
};

const clientPreflight: PairPreflightView = { ...hostPreflight, role: "client" };

type PreflightEvent = { payload: PairPreflightView };
let emit: ((event: PreflightEvent) => void) | undefined;

beforeEach(() => {
  emit = undefined;
  vi.clearAllMocks();
  camera.state = { status: "ready", data: true };
  vi.mocked(listen).mockImplementation(async (event, handler) => {
    if (event === PAIR_PREFLIGHT_EVENT) {
      emit = handler as (event: PreflightEvent) => void;
    }
    return () => undefined;
  });
  vi.mocked(api.pairLoginHostDial).mockResolvedValue(hostView);
  vi.mocked(api.pairLoginClientDial).mockResolvedValue(undefined);
  vi.mocked(api.pairLoginPreflightCancel).mockResolvedValue(undefined);
  vi.mocked(scanQrOnce).mockResolvedValue(clientPreflight.deepLink);
});

afterEach(cleanup);

describe("PairPreflightPanel", () => {
  it("shows the local public-init address, QR and copyable link", () => {
    render(
      <PairPreflightPanel
        initial={hostPreflight}
        onHostReady={vi.fn()}
        onClientAccepted={vi.fn()}
        onCancel={vi.fn()}
      />,
    );

    expect(screen.getByText("10.127.12.34")).toBeInTheDocument();
    expect(screen.getByTestId("pair-qr")).toHaveAttribute("data-value", hostPreflight.deepLink);
    expect(screen.getByText(hostPreflight.deepLink)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "复制配对地址" })).toBeInTheDocument();
  });

  it("dials the peer from host role and hands over the host view", async () => {
    const onHostReady = vi.fn();
    render(
      <PairPreflightPanel
        initial={hostPreflight}
        onHostReady={onHostReady}
        onClientAccepted={vi.fn()}
        onCancel={vi.fn()}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "连接对方" }));
    expect(
      await screen.findByText("请输入对方 public-init 内网 IP 或配对链接"),
    ).toBeInTheDocument();
    const field = screen.getByLabelText("对方 public-init 内网 IP 或配对链接");
    fireEvent.input(field, { target: { value: "10.127.12.35" } });
    fireEvent.click(screen.getByRole("button", { name: "连接对方" }));

    await waitFor(() => expect(api.pairLoginHostDial).toHaveBeenCalledWith("10.127.12.35"));
    await waitFor(() => expect(onHostReady).toHaveBeenCalledWith(hostView));
  });

  it("dials from client role and reports acceptance", async () => {
    const onClientAccepted = vi.fn();
    render(
      <PairPreflightPanel
        initial={clientPreflight}
        onHostReady={vi.fn()}
        onClientAccepted={onClientAccepted}
        onCancel={vi.fn()}
      />,
    );

    const field = screen.getByLabelText("对方 public-init 内网 IP 或配对链接");
    fireEvent.input(field, { target: { value: hostPreflight.deepLink } });
    fireEvent.click(screen.getByRole("button", { name: "连接对方" }));

    await waitFor(() =>
      expect(api.pairLoginClientDial).toHaveBeenCalledWith(hostPreflight.deepLink),
    );
    await waitFor(() => expect(onClientAccepted).toHaveBeenCalledTimes(1));
  });

  it("scans a peer QR into the dial flow", async () => {
    const onHostReady = vi.fn();
    render(
      <PairPreflightPanel
        initial={hostPreflight}
        onHostReady={onHostReady}
        onClientAccepted={vi.fn()}
        onCancel={vi.fn()}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "扫描二维码" }));
    await waitFor(() => expect(scanQrOnce).toHaveBeenCalledTimes(1));
    await waitFor(() =>
      expect(api.pairLoginHostDial).toHaveBeenCalledWith(clientPreflight.deepLink),
    );
    expect(onHostReady).toHaveBeenCalledWith(hostView);
  });

  it("handles accepted preflight events", async () => {
    const onHostReady = vi.fn();
    render(
      <PairPreflightPanel
        initial={hostPreflight}
        onHostReady={onHostReady}
        onClientAccepted={vi.fn()}
        onCancel={vi.fn()}
      />,
    );
    await waitFor(() => expect(emit).toBeDefined());

    act(() => {
      emit?.({
        payload: {
          ...hostPreflight,
          status: "accepted",
          peerPublicInitIp: "10.127.12.35",
          hostView,
        },
      });
    });

    expect(onHostReady).toHaveBeenCalledWith(hostView);
  });

  it("shows expiration and cancels the preflight listener", async () => {
    const onCancel = vi.fn();
    render(
      <PairPreflightPanel
        initial={{ ...hostPreflight, status: "expired" }}
        onHostReady={vi.fn()}
        onClientAccepted={vi.fn()}
        onCancel={onCancel}
      />,
    );

    expect(screen.getByText("配对等待已过期")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "返回" }));
    await waitFor(() => expect(api.pairLoginPreflightCancel).toHaveBeenCalledTimes(1));
    expect(onCancel).toHaveBeenCalledTimes(1);
  });
});
