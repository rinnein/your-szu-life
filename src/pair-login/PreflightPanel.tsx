import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { Button, Card, LoadingIndicator, TextField } from "material/react";
import { QRCodeSVG } from "qrcode.react";
import { Banner, bindField, toast } from "../ui";
import { errorMessage } from "../async-state";
import { usePending } from "../use-pending";
import { copyText } from "../clipboard";
import { isScanCancelled, scanQrOnce, useCameraAvailability } from "../qr-scan";
import { pairLoginClientDial, pairLoginHostDial, pairLoginPreflightCancel } from "./api";
import type { PairHostView, PairPreflightView } from "./types";

/** 事件名与 Rust 侧 `PAIR_PREFLIGHT_EVENT` 一致。 */
export const PAIR_PREFLIGHT_EVENT = "pair-login-preflight-changed";

/**
 * 公共配对预交换面板：展示本机 public-init 地址/二维码/链接，等待对端拨入，
 * 也可输入对方地址、扫码或打开配对链接主动连接。
 */
export function PairPreflightPanel({
  initial,
  onHostReady,
  onClientAccepted,
  onCancel,
}: {
  initial: PairPreflightView;
  onHostReady: (view: PairHostView) => void;
  onClientAccepted: () => void;
  onCancel: () => void;
}) {
  const [view, setView] = useState(initial);
  const [target, setTarget] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const pending = usePending();
  const camera = useCameraAvailability();
  const canScan = camera.status === "ready" && camera.data;
  const busy = pending.isPending("dial");
  const hostReady = useRef(onHostReady);
  const clientAccepted = useRef(onClientAccepted);
  hostReady.current = onHostReady;
  clientAccepted.current = onClientAccepted;
  const handledAccepted = useRef(false);

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | undefined;
    void listen<PairPreflightView>(PAIR_PREFLIGHT_EVENT, ({ payload }) => {
      if (!active) return;
      setView(payload);
      if (payload.status === "accepted" && !handledAccepted.current) {
        handledAccepted.current = true;
        if (payload.role === "host" && payload.hostView) {
          hostReady.current(payload.hostView);
        } else if (payload.role === "client") {
          clientAccepted.current();
        }
      }
    })
      .then((stop) => {
        if (active) unlisten = stop;
        else stop();
      })
      .catch(() => undefined);
    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  const cancel = useCallback(async () => {
    await pairLoginPreflightCancel().catch(() => undefined);
    onCancel();
  }, [onCancel]);

  const dial = async (value: string) => {
    const trimmed = value.trim();
    if (!trimmed) {
      setError("请输入对方 public-init 内网 IP 或配对链接");
      return;
    }
    const outcome = await pending.run("dial", async () => {
      if (view.role === "host") return pairLoginHostDial(trimmed);
      await pairLoginClientDial(trimmed);
      return null;
    });
    if (!outcome.ok) {
      if (!outcome.skipped) setError(errorMessage(outcome.error));
      return;
    }
    setError(null);
    if (view.role === "host" && outcome.value) {
      handledAccepted.current = true;
      onHostReady(outcome.value);
    } else if (view.role === "client") {
      handledAccepted.current = true;
      onClientAccepted();
    }
  };

  const scan = async () => {
    try {
      const content = await scanQrOnce();
      setTarget(content);
      await dial(content);
    } catch (cause) {
      if (isScanCancelled(cause)) return;
      toast.danger("无法扫码", { description: errorMessage(cause) });
    }
  };

  const copyLink = async () => {
    const ok = await copyText(view.deepLink);
    setCopied(ok);
    if (ok) toast.success("配对地址已复制");
    else toast.warning("无法自动复制，请手动选择下方地址");
  };

  if (view.status === "expired" || view.status === "failed") {
    return (
      <Card variant="outlined">
        <div slot="headline">{view.role === "host" ? "远程授权登录" : "等待新设备连接"}</div>
        <div slot="subhead">
          {view.status === "expired"
            ? "配对等待已过期，请重新发起。"
            : "配对预交换未完成，请重试。"}
        </div>
        <div className="grid justify-items-start gap-3">
          <Banner status={view.status === "expired" ? "warning" : "danger"}>
            <Banner.Title>
              {view.status === "expired" ? "配对等待已过期" : "配对预交换失败"}
            </Banner.Title>
            <Banner.Description>
              {view.error ?? "请确认两台设备都已加入公共网络后重试。"}
            </Banner.Description>
          </Banner>
          <Button variant="text" onClick={() => void cancel()}>
            返回
          </Button>
        </div>
      </Card>
    );
  }

  if (view.status === "accepted") {
    return (
      <Card variant="outlined">
        <div slot="headline">远程授权登录</div>
        <div slot="subhead">已通过 public-init 完成预交换，正在继续。</div>
        <p className="status-line" role="status">
          <LoadingIndicator size={20} aria-hidden="true" />
          正在继续…
        </p>
      </Card>
    );
  }

  return (
    <Card variant="outlined">
      <div slot="headline">{view.role === "host" ? "远程授权登录" : "等待新设备连接"}</div>
      <div slot="subhead">
        {view.role === "host"
          ? "让已登录设备输入本机 public-init 地址、扫描二维码或打开下方链接；也可以主动连接对方。"
          : "让新设备输入本机 public-init 地址、扫描二维码或打开下方链接；也可以主动连接新设备。"}
      </div>
      <div className="grid gap-3">
        <div className="grid justify-items-center gap-2">
          <QRCodeSVG
            value={view.deepLink}
            size={208}
            level="M"
            marginSize={4}
            title="配对地址二维码"
            role="img"
            aria-label="配对地址二维码"
          />
          <dl className="detail-list w-full">
            <dt>本机 public-init 地址</dt>
            <dd className="tabular-nums">{view.publicInitIp}</dd>
          </dl>
          <code className="max-w-full break-all text-xs text-muted" tabIndex={0}>
            {view.deepLink}
          </code>
          <Button variant="tonal" onClick={() => void copyLink()}>
            {copied ? "已复制" : "复制配对地址"}
          </Button>
        </div>
        <div className="card-group">
          <p className="card-group-title">或主动连接对方</p>
          <div className="grid gap-2">
            <TextField
              label="对方 public-init 内网 IP 或配对链接"
              value={target}
              error={error !== null}
              supportingText={
                error ?? "例如 10.127.12.34 或 your-szu-life://page/pair-login?ip=..."
              }
              {...bindField(setTarget)}
            />
            <div className="flex flex-wrap gap-2">
              <Button variant="filled" disabled={busy} onClick={() => void dial(target)}>
                {busy && <LoadingIndicator size={16} />}
                连接对方
              </Button>
              {canScan && (
                <Button variant="tonal" disabled={busy} onClick={() => void scan()}>
                  扫描二维码
                </Button>
              )}
              <Button variant="text" onClick={() => void cancel()}>
                取消
              </Button>
            </div>
          </div>
        </div>
      </div>
    </Card>
  );
}
