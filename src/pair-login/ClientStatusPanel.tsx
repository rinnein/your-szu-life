import { Card, List, ListItem } from "material/react";
import { Chip } from "../ui";
import type { PairClientStatusView, PairPeerState } from "./types";

const PEER_STATE_LABEL: Record<PairPeerState, string> = {
  discovered: "等待匹配",
  unreachable: "配对信息探测失败",
  mismatch: "不匹配",
  matched: "已匹配",
};

function nodeText(status: PairClientStatusView): string {
  if (status.stage === "failed") return "未运行";
  if (!status.nodeReady) return "启动中…";
  return status.overlayIp ? `已就绪 · ${status.overlayIp}` : "已就绪";
}

function matchText(status: PairClientStatusView): string {
  switch (status.stage) {
    case "starting":
      return "等待节点启动";
    case "waitingPeers":
      return "等待发现节点";
    case "matching":
      return status.peers.length > 0
        ? `正在匹配 ${status.peers.length} 个节点`
        : "正在匹配目标设备";
    case "connected":
      return "已匹配目标设备";
    case "failed":
      if (status.peers.some((peer) => peer.state === "matched")) return "已匹配目标设备";
      return status.peers.length > 0 ? "未匹配到目标设备" : "未发现节点";
  }
}

function connectionText(status: PairClientStatusView): string {
  switch (status.stage) {
    case "connected":
      return "已连接";
    case "failed":
      return "连接失败";
    default:
      return "连接中…";
  }
}

function connectionColor(status: PairClientStatusView): "success" | "danger" | "info" {
  switch (status.stage) {
    case "connected":
      return "success";
    case "failed":
      return "danger";
    default:
      return "info";
  }
}

/** 授权页的 EasyTier 节点匹配与连接状态面板。 */
export function PairClientStatusPanel({
  status,
  className,
}: {
  status: PairClientStatusView;
  className?: string;
}) {
  return (
    <Card variant="outlined" className={className}>
      <div slot="headline">EasyTier 节点状态</div>
      <div slot="subhead">临时配对网络的节点发现、匹配与连接情况。</div>
      <dl className="detail-list">
        <dt>本机节点</dt>
        <dd>{nodeText(status)}</dd>
        <dt>节点匹配</dt>
        <dd>{matchText(status)}</dd>
        <dt>连接状态</dt>
        <dd>
          <Chip color={connectionColor(status)}>{connectionText(status)}</Chip>
        </dd>
      </dl>
      {status.peers.length > 0 ? (
        <List aria-label="已发现的 EasyTier 节点" className="mt-3">
          {status.peers.map((peer) => (
            <ListItem
              key={peer.ipv4}
              value={peer.ipv4}
              headline={peer.hostname || "未命名节点"}
              supportingText={`${peer.ipv4}${
                peer.latencyMs != null ? ` · ${peer.latencyMs} ms` : ""
              }`}
              trailingText={PEER_STATE_LABEL[peer.state]}
            />
          ))}
        </List>
      ) : (
        status.stage !== "starting" && (
          <p className="mt-3 text-sm text-muted">
            {status.stage === "failed"
              ? "这个配对网络里没有发现其它 EasyTier 节点。"
              : "正在临时配对网络中等待其它节点出现。"}
          </p>
        )
      )}
    </Card>
  );
}
