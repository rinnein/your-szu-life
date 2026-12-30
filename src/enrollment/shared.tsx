import { useEffect, useRef } from "react";
import { Select, SelectOption } from "material/react";
import { LuMapPin } from "react-icons/lu";
import { toast } from "../ui";
import type { Campus, Course } from "./model";
export { ModuleHeader } from "../components";
export function campusLabel(campus: Campus) {
  return campus.name.trim() || campus.code.trim();
}

function recognizedCampus(name: string) {
  const value = name.trim();
  if (value.includes("粤海")) return "粤海校区";
  if (value.includes("丽湖")) return "丽湖校区";
  if (value.includes("沧海")) return "沧海校区";
  return value;
}

function campusMatches(left: Campus, right: Campus) {
  const leftName = recognizedCampus(left.name);
  const rightName = recognizedCampus(right.name);
  if (leftName && rightName) return leftName === rightName;
  if (left.code.trim() && right.code.trim()) return left.code.trim() === right.code.trim();
  return undefined;
}

export function hasCrossCampusTeaching(
  studentCampus: Campus | null | undefined,
  teachingCampuses: Campus[] | undefined,
) {
  return (
    !!studentCampus &&
    !!teachingCampuses?.some((campus) => campusMatches(studentCampus, campus) === false)
  );
}

export function CourseCampusWarning({
  course,
  studentCampus,
}: {
  course: Course;
  studentCampus?: Campus | null;
}) {
  const campuses = course.teachingCampuses ?? [];
  if (!hasCrossCampusTeaching(studentCampus, campuses) || !studentCampus) return null;
  const locations = [
    ...new Map(
      campuses.map((campus) => {
        const label = campusLabel(campus) || "授课校区待定";
        return [recognizedCampus(label) || label, label] as const;
      }),
    ).values(),
  ];
  return (
    <p role="note" className="mt-1 flex items-start gap-1 text-xs text-warning">
      <LuMapPin className="mt-0.5 size-3.5 shrink-0" aria-hidden="true" />
      <span>
        跨校区 · 实际授课校区：{locations.join(" / ")}（学生默认校区：{campusLabel(studentCampus)}）
      </span>
    </p>
  );
}

export function OperationError({
  message,
  onRetry,
  onDismiss,
}: {
  message?: string;
  onRetry?: () => void;
  onDismiss?: () => void;
}) {
  const lastToastRef = useRef<string | undefined>(undefined);
  useEffect(() => {
    if (message && message !== lastToastRef.current) {
      lastToastRef.current = message;
      toast.danger(message, {
        actionLabel: onRetry ? "重试" : undefined,
        onAction: onRetry,
        onClose: onDismiss,
      });
    }
  }, [message, onRetry, onDismiss]);

  return null;
}
export function Choice({
  label,
  value,
  onChange,
  items,
  disabled = false,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  items: { id: string; label: string }[];
  disabled?: boolean;
}) {
  return (
    <Select
      label={label}
      aria-label={label}
      value={value || ""}
      disabled={disabled}
      onChange={(e: any) => {
        const val = e.detail?.value ?? e.target?.value;
        onChange(String(val ?? ""));
      }}
    >
      {items.map((i) => (
        <SelectOption key={i.id} value={i.id}>
          {i.label}
        </SelectOption>
      ))}
    </Select>
  );
}
export const categories: Record<string, string> = {
  TJKC: "本班推荐",
  FANKC: "方案内课程",
  FAWKC: "方案外课程",
  XGXK: "通识选修",
  TYKC: "体育课程",
  FXKC: "辅修课程",
  MOOC: "在线课程",
};
export const phases: Record<string, string> = {
  pending: "等待开始",
  monitoring: "监控余量",
  dropping: "确认退课",
  selecting: "选课中",
  restoring: "回抢旧课",
  uncertain: "待核验",
  completed: "已完成",
  stopped: "已停止",
};
