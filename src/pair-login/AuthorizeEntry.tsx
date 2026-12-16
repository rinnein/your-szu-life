import { useState } from "react";
import { createPortal } from "react-dom";
import { Button, Card, Dialog, LoadingIndicator, TextField } from "material/react";
import { SettingList, SettingRow, bindField, toast } from "../ui";
import { errorMessage } from "../async-state";
import { usePending } from "../use-pending";
import { useAuth } from "../auth";
import { useLogicalNavigation } from "../logical-navigation";
import { isScanCancelled, scanQrOnce, useCameraAvailability } from "../qr-scan";
import { pairLoginClientDial, pairLoginClientWait } from "./api";
import { PairPreflightPanel } from "./PreflightPanel";
import type { PairPreflightView } from "./types";

/**
 * 设置-个人信息里的「授权其他设备登录」入口：支持输入对方 public-init 内网 IP
 * 或配对链接/扫码主动连接，也支持展示本机地址等待新设备连接。
 */
export function PairAuthorizeEntry() {
  const { state } = useAuth();
  const signedIn = "Authenticated" in state;
  const navigation = useLogicalNavigation();
  const camera = useCameraAvailability();
  const canScan = camera.status === "ready" && camera.data;
  const noCamera = camera.status === "ready" && !camera.data;
  const [open, setOpen] = useState(false);
  const [target, setTarget] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [preflight, setPreflight] = useState<PairPreflightView | null>(null);
  const { run, isPending } = usePending();
  const busy = isPending("dial");
  const waiting = isPending("wait");

  const close = () => {
    if (busy) return;
    setOpen(false);
    setError(null);
  };

  const submit = async (value: string) => {
    const trimmed = value.trim();
    if (!trimmed) {
      setError("请输入对方 public-init 内网 IP 或配对链接");
      return;
    }
    const result = await run("dial", () => pairLoginClientDial(trimmed));
    if (!result.ok) {
      if (!result.skipped) setError(errorMessage(result.error));
      return;
    }
    setError(null);
    setOpen(false);
    await navigation.push("/pair-login");
  };

  const scan = async () => {
    try {
      const content = await scanQrOnce();
      setTarget(content);
      await submit(content);
    } catch (cause) {
      // 用户取消取景器是正常路径，不当作失败提示。
      if (isScanCancelled(cause)) return;
      toast.danger("无法扫码", { description: errorMessage(cause) });
    }
  };

  const startWaiting = async () => {
    const result = await run("wait", () => pairLoginClientWait());
    if (!result.ok) {
      if (!result.skipped) {
        toast.danger("无法进入等待配对", { description: errorMessage(result.error) });
      }
      return;
    }
    setPreflight(result.value);
  };

  if (preflight) {
    return (
      <PairPreflightPanel
        initial={preflight}
        onHostReady={() => undefined}
        onClientAccepted={() => {
          setPreflight(null);
          void navigation.push("/pair-login");
        }}
        onCancel={() => setPreflight(null)}
      />
    );
  }

  return (
    <>
      <Card variant="outlined">
        <div slot="headline">授权其他设备登录</div>
        <div slot="subhead">
          为一台正在初始化的新设备完成统一认证。需要新设备先在登录步骤打开「远程授权登录」。
        </div>
        <SettingList>
          <SettingRow
            title="输入地址或扫码连接"
            description={
              signedIn
                ? "输入新设备的 public-init 内网 IP、粘贴配对链接或扫码，预交换后核对 6 位码再发送凭据。"
                : "需要先在本机完成统一认证。"
            }
          >
            <Button variant="tonal" disabled={!signedIn} onClick={() => setOpen(true)}>
              开始授权
            </Button>
          </SettingRow>
          <SettingRow
            title="等待新设备连接"
            description={
              signedIn
                ? "展示本机 public-init 地址、二维码和配对链接，让新设备输入地址、扫码或打开链接连入。"
                : "需要先在本机完成统一认证。"
            }
          >
            <Button
              variant="tonal"
              disabled={!signedIn || waiting}
              onClick={() => void startWaiting()}
            >
              {waiting && <LoadingIndicator size={16} />}
              等待连接
            </Button>
          </SettingRow>
        </SettingList>
      </Card>

      {open &&
        createPortal(
          <Dialog
            open
            onClose={close}
            headline="授权其他设备登录"
            size="small"
            actions={
              <>
                <Button variant="text" disabled={busy} onClick={close}>
                  取消
                </Button>
                <Button variant="filled" disabled={busy} onClick={() => void submit(target)}>
                  继续
                </Button>
              </>
            }
          >
            <div className="grid gap-3">
              <p className="text-sm text-muted">
                在新设备的「账户与个人信息」里点击「远程授权登录」，然后输入它显示的 public-init
                内网 IP、扫描二维码或粘贴完整配对链接。
              </p>
              <TextField
                label="对方 public-init 内网 IP 或配对链接"
                value={target}
                error={error !== null}
                supportingText={
                  error ?? "例如 10.127.12.34 或 your-szu-life://page/pair-login?ip=..."
                }
                {...bindField(setTarget)}
              />
              {canScan && (
                <div>
                  <Button variant="tonal" disabled={busy} onClick={() => void scan()}>
                    扫描二维码
                  </Button>
                </div>
              )}
              {noCamera && (
                <p className="text-xs text-muted">
                  未检测到摄像头，可粘贴 public-init 地址或配对链接。
                </p>
              )}
            </div>
          </Dialog>,
          document.body,
        )}
    </>
  );
}
