/**
 * 签到/打卡模块的前端类型镜像（对应 szu-signin / szu-lms 的 Rust 模型）。
 * 序列化命名沿用后端：嵌套条目 snake_case，顶层快照 camelCase。
 */

/** 内置教学地点（signin-buildings.json，GCJ-02）。 */
export interface Building {
  id: number;
  name: string;
  name_en: string;
  campus: string;
  latitude_gcj02: number;
  longitude_gcj02: number;
  radius_m: number;
  status: string;
}

export function isProvisional(building: Building): boolean {
  return building.status === "provisional";
}

/** 课表中的一个课次。 */
export interface TimetableSession {
  date: string;
  course_name: string;
  building_name?: string;
  building_name_en?: string;
  classroom?: string;
  start_ms: number;
  end_ms: number;
  semester?: string;
}

export interface TimetableCache {
  fetched_at_ms: number;
  semester?: string;
  sessions: TimetableSession[];
}

/** 畅课待签项（szu-lms rollcall::RollcallItem，字段名与后端 serde 输出一致）。 */
export interface RollcallItem {
  rollcall_id: number;
  is_number: boolean;
  is_radar: boolean;
  course_id: number;
  course_title: string;
  student_rollcall_id: number;
  /** 畅课原始 `type` 字段（Rust 侧 `#[serde(rename = "type")]`）。 */
  type?: string;
  status?: string;
}

export type RollcallMethod = "radar" | "number" | "qr" | "unknown";

export function rollcallMethod(item: RollcallItem): RollcallMethod {
  if (item.is_radar) return "radar";
  if (item.is_number) return "number";
  switch (item.type) {
    case "qr":
    case "qr_rollcall":
    case "qrcode":
      return "qr";
    case "number":
    case "number_rollcall":
      return "number";
    case "radar":
    case "gps":
      return "radar";
    default:
      return "unknown";
  }
}

export function needAnswer(item: RollcallItem): boolean {
  return item.status !== "on_call_fine";
}

/** 点名状态的界面文案；未知状态按「进行中」呈现。 */
const ROLLCALL_STATUS_LABEL: Record<string, string> = {
  on_call: "进行中",
  on_call_fine: "已签到",
  absent: "缺席",
};

export function rollcallStatusLabel(status: string | undefined): string {
  return (status && ROLLCALL_STATUS_LABEL[status]) || "进行中";
}

/** 签到方式的界面文案。 */
export const ROLLCALL_METHOD_LABEL: Record<RollcallMethod, string> = {
  radar: "雷达",
  number: "数字",
  qr: "扫码",
  unknown: "其它",
};

/** 雷达默认点解析结果（camelCase，Rust ResolvedPoint）。 */
export interface ResolvedPoint {
  latitude: number;
  longitude: number;
  label: string;
  source: "last_success" | "timetable" | "fallback" | "saved_point";
  fenceRadiusM?: number;
  savedPointId?: string;
}

/** 用户手动 GPS 定位并记录的签到坐标点（camelCase，Rust SavedPoint）。 */
export interface SavedPoint {
  id: string;
  name: string;
  courseName: string;
  latitudeGcj02: number;
  longitudeGcj02: number;
  createdAtMs: number;
}

/** 设备定位结果（Rust szu_core::location::LocationOutcome）。 */
export type LocationOutcome =
  | {
      status: "ok";
      latitude: number;
      longitude: number;
      accuracyM?: number | null;
      provider: string;
      isWgs84: boolean;
    }
  | { status: "unsupported" };

/** SZU 上次照片视图（camelCase，Rust LastPhotoView）。 */
export interface LastPhotoView {
  hasPhoto: boolean;
  thumbnail?: string;
}

/** 签到自动化设置（camelCase，Rust SigninAutomationSettings）。默认均关闭。 */
export interface SigninAutomationSettings {
  /** 畅课雷达点名自动签到 */
  lmsAutoRadar: boolean;
  /** SZU（实验性）签到提醒与自动签到的总开关 */
  szuEnabled: boolean;
}

/** 共享码种类：数字签到码（随点名结束失效）或二维码 data（15s 有效期）。 */
export type SharedCodeKind = "number" | "qr";

/** 签到码共享房间事件（Rust ShareEvent，tag=type content=data；变体字段保持 snake_case）。 */
export type ShareEvent =
  | { type: "roomJoined"; data: { course_id: number } }
  | { type: "roomClosed"; data: { course_id: number } }
  | {
      type: "matched";
      data: { course_id: number; ok: boolean; message: string; kind: SharedCodeKind };
    }
  | {
      type: "shared";
      data: { course_id: number; ok: boolean; message: string; kind: SharedCodeKind };
    }
  | { type: "error"; data: { message: string } };

export function localDateKey(date: Date = new Date()): string {
  const year = date.getFullYear();
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `${year}-${month}-${day}`;
}

export function formatSessionTime(startMs: number, endMs: number): string {
  const start = new Date(startMs);
  const end = new Date(endMs);
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${pad(start.getHours())}:${pad(start.getMinutes())} - ${pad(end.getHours())}:${pad(end.getMinutes())}`;
}
