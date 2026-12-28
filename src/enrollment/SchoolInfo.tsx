import { useEffect, useState, useSyncExternalStore } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Button } from "material/react";
import { Chip } from "../ui";
import { useChannelSubscription } from "../tauri-channel";
import type { Mode } from "./model";

type Batch = {
  code?: string;
  name?: string;
  typeName?: string;
  tacticName?: string;
  beginTime?: string;
  endTime?: string;
  active?: string | number;
};
type Info = {
  batches?: Batch[];
  updatedAt?: number;
  error?: string;
  pending?: boolean;
};
const entries = new Map<string, Info>();
const inflight = new Map<string, Promise<void>>();
const listeners = new Set<() => void>();
const empty: Info = {};
const emit = () => listeners.forEach((fn) => fn());

async function fetchInfo(key: string, mode: Mode) {
  if (inflight.has(key)) return inflight.get(key);
  entries.set(key, { ...entries.get(key), pending: true });
  emit();
  const request = (async () => {
    try {
      const raw = await invoke<{ dataList?: Batch[] }>("enrollment_command", {
        action: { type: "batchInfo", mode },
      });
      if (!Array.isArray(raw.dataList)) throw Error("学校信息格式暂不可用");
      entries.set(key, { batches: raw.dataList, updatedAt: Date.now() });
    } catch (e) {
      entries.set(key, { ...entries.get(key), error: String(e), pending: false });
    } finally {
      inflight.delete(key);
      emit();
    }
  })();
  inflight.set(key, request);
  return request;
}

function useInfo(account: string, mode: Mode) {
  const key = `${account}:${mode}:batchInfo`;
  const value = useSyncExternalStore(
    (fn) => {
      listeners.add(fn);
      return () => {
        listeners.delete(fn);
      };
    },
    () => entries.get(key) ?? empty,
  );
  return { key, value };
}

type OnlineUsersEvent = {
  online?: number | null;
  updatedAt?: number | null;
  error?: string | null;
};

export function OnlineUsers({ account, mode }: { account: string; mode: Mode }) {
  const [value, setValue] = useState<OnlineUsersEvent>({});
  // 在线人数由后端轮询并推送，组件只负责展示。
  useChannelSubscription<OnlineUsersEvent>(
    "watch_enrollment_online_users",
    (event) => {
      if (event) setValue(event);
    },
    { mode },
    { key: `${account}:${mode}` },
  );
  return (
    <span className="text-xs text-muted">
      在线人数：{value.online ?? "暂不可用"}
      {value.updatedAt && ` · ${new Date(value.updatedAt).toLocaleTimeString()}`}
      {value.error && "（更新失败）"}
    </span>
  );
}

type BatchStatus = "ongoing" | "upcoming" | "ended" | "unknown";

function parseBatchTime(raw?: string): number | null {
  if (!raw) return null;
  const ms = Date.parse(raw.replace(" ", "T"));
  return Number.isNaN(ms) ? null : ms;
}

function batchStatus(row: Batch, now: number): BatchStatus {
  const begin = parseBatchTime(row.beginTime);
  const end = parseBatchTime(row.endTime);
  if (begin === null || end === null) return "unknown";
  if (now < begin) return "upcoming";
  if (now > end) return "ended";
  return "ongoing";
}

const statusLabels: Record<BatchStatus, string> = {
  ongoing: "进行中",
  upcoming: "未开始",
  ended: "已结束",
  unknown: "时间未提供",
};

const statusColors: Record<BatchStatus, "success" | "info" | "default" | "warning"> = {
  ongoing: "success",
  upcoming: "info",
  ended: "default",
  unknown: "warning",
};

function tacticOf(tacticName?: string): string | null {
  const value = tacticName?.trim();
  if (!value) return null;
  if (value.includes("抽签") || value.includes("摇号") || value.includes("随机")) return "抽签";
  if (value.includes("先到先得") || value.includes("抢课")) return "抢课";
  return value;
}

export function BatchInfo({ account, mode }: { account: string; mode: Mode }) {
  const { key, value } = useInfo(account, mode);
  const [visible, setVisible] = useState(!document.hidden);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const fn = () => setVisible(!document.hidden);
    document.addEventListener("visibilitychange", fn);
    return () => document.removeEventListener("visibilitychange", fn);
  }, []);
  useEffect(() => {
    if (!visible) return;
    void fetchInfo(key, mode);
    const timer = setInterval(() => setNow(Date.now()), 30_000);
    return () => clearInterval(timer);
  }, [key, mode, visible]);
  const rows = value.batches ?? [];
  const activeCount = rows.filter((row) => String(row.active) === "1").length;
  return (
    <section aria-label="当前选课批次" className="grid gap-2 rounded-xl bg-default p-4 text-sm">
      <div className="flex items-center justify-between">
        <strong>选课阶段与时间</strong>
        <Button
          size="xs"
          variant="text"
          disabled={!!value.pending}
          onClick={() => {
            setNow(Date.now());
            void fetchInfo(key, mode);
          }}
        >
          刷新批次
        </Button>
      </div>
      {activeCount > 1 && <p>学校标记了多个当前激活批次</p>}
      {rows.length === 0 && !value.error && <p>学校暂未提供选课阶段</p>}
      {rows.length > 0 && (
        <ol className="grid gap-2" aria-label="选课阶段列表">
          {[...rows]
            .sort((a, b) => {
              const activeDiff =
                Number(String(b.active) === "1") - Number(String(a.active) === "1");
              if (activeDiff !== 0) return activeDiff;
              return (
                (parseBatchTime(a.beginTime) ?? Infinity) -
                (parseBatchTime(b.beginTime) ?? Infinity)
              );
            })
            .map((row, i) => {
              const status = batchStatus(row, now);
              const tactic = tacticOf(row.tacticName);
              const isActive = String(row.active) === "1";
              return (
                <li
                  key={row.code ?? i}
                  aria-label={`${row.name ?? "未命名批次"} · ${row.typeName ?? "阶段未提供"}`}
                  className="grid gap-1 rounded-inner border border-separator/50 bg-surface p-3"
                >
                  <div className="flex flex-wrap items-center gap-1.5">
                    <strong>{row.name ?? "未命名批次"}</strong>
                    <span>· {row.typeName ?? "阶段未提供"}</span>
                    {isActive && (
                      <Chip size="sm" color="accent" variant="soft">
                        当前激活阶段
                      </Chip>
                    )}
                    <Chip size="sm" color={statusColors[status]} variant="soft">
                      {statusLabels[status]}
                    </Chip>
                    {tactic && (
                      <Chip size="sm" color="default" variant="soft">
                        {tactic}
                      </Chip>
                    )}
                  </div>
                  <p className="text-xs text-muted">策略：{row.tacticName ?? "未提供"}</p>
                  <p className="text-xs text-muted tabular-nums">
                    {row.beginTime ?? "开始时间未提供"} — {row.endTime ?? "结束时间未提供"}
                  </p>
                </li>
              );
            })}
        </ol>
      )}
      {value.error && (
        <p role="status">
          {value.error}
          {value.updatedAt ? "（显示历史数据）" : ""}
        </p>
      )}
      {value.updatedAt && (
        <p className="text-xs text-muted">更新于 {new Date(value.updatedAt).toLocaleString()}</p>
      )}
    </section>
  );
}
