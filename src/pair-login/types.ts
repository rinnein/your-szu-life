/** 远程授权登录的前后端契约（Rust 侧 camelCase 序列化）。 */

export type PairDevice = {
  /** 设备名（Android 可能是型号，桌面是 hostname）。 */
  name: string;
  /** `std::env::consts::OS`，如 android / linux / windows。 */
  platform: string;
  appVersion: string;
};

export type PairHostStatus = "waiting" | "connected" | "accepted" | "expired";

export type PairHostView = {
  status: PairHostStatus;
  /** 只用于两端肉眼核对的 6 位码。 */
  code: string;
  expiresAtMs: number;
};

export type PairRole = "host" | "client";

export type PairPreflightStatus = "waiting" | "accepted" | "expired" | "failed";

export type PairPreflightView = {
  role: PairRole;
  status: PairPreflightStatus;
  /** 本机 public-init 虚拟 IPv4。 */
  publicInitIp: string;
  /** your-szu-life://page/pair-login?ip=<publicInitIp> */
  deepLink: string;
  expiresAtMs: number;
  peerPublicInitIp?: string;
  hostView?: PairHostView;
  error?: string;
};

export type PairPeerView = {
  code: string;
  device: PairDevice;
};

export type PairClientStage = "starting" | "waitingPeers" | "matching" | "connected" | "failed";

export type PairPeerState = "discovered" | "unreachable" | "mismatch" | "matched";

export type PairClientPeerView = {
  hostname: string;
  ipv4: string;
  latencyMs: number | null;
  state: PairPeerState;
};

export type PairClientStatusView = {
  stage: PairClientStage;
  nodeReady: boolean;
  overlayIp: string | null;
  peers: PairClientPeerView[];
};

export type PairCredentials = {
  campusCardNumber: string;
  password: string;
};
