/** 远程授权登录的 Tauri 命令包装。密码只在 Rust 侧与一次性返回值中出现。 */
import { invoke } from "@tauri-apps/api/core";
import { createTaskChannel } from "../tauri-channel";
import type {
  PairClientStatusView,
  PairCredentials,
  PairHostView,
  PairPeerView,
  PairPreflightView,
} from "./types";

/** host（未登录的新设备）进入等待配对，监听 public-init 预交换端口。 */
export function pairLoginHostWait() {
  return invoke<PairPreflightView>("pair_login_host_wait");
}

/** host 主动通过对方 public-init 内网 IP / 配对链接预交换并启动临时 host 会话。 */
export function pairLoginHostDial(target: string) {
  return invoke<PairHostView>("pair_login_host_dial", { target });
}

export function pairLoginHostCancel() {
  return invoke<void>("pair_login_host_cancel");
}

/** 一次性取走授权端发来的凭据；取走后 host 会话即被销毁。 */
export function pairLoginTakeCredentials() {
  return invoke<PairCredentials | null>("pair_login_take_credentials");
}

/** client（已登录授权端）进入等待配对，监听 public-init 预交换端口。 */
export function pairLoginClientWait() {
  return invoke<PairPreflightView>("pair_login_client_wait");
}

/** client 主动通过对方 public-init 内网 IP / 配对链接预交换并保存邀请。 */
export function pairLoginClientDial(target: string) {
  return invoke<void>("pair_login_client_dial", { target });
}

/** 取消 public-init 上的配对预交换等待。 */
export function pairLoginPreflightCancel() {
  return invoke<void>("pair_login_preflight_cancel");
}

/** 加入临时配对网络并拉取新设备信息；节点匹配与连接状态经 Channel 实时推送。 */
export function pairLoginConnect(onStatus: (status: PairClientStatusView) => void) {
  const channel = createTaskChannel<PairClientStatusView>(onStatus);
  return invoke<PairPeerView>("pair_login_client_connect", { onStatus: channel });
}

export function pairLoginAuthorize() {
  return invoke<void>("pair_login_client_authorize");
}

export function pairLoginCancel() {
  return invoke<void>("pair_login_client_cancel");
}
