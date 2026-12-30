import { Button, TextField } from "material/react";
import { bindField } from "../ui";
import { LuCheck } from "react-icons/lu";
import { useState } from "react";

export const emptyFilters = {
  teacher: "",
  time: "",
  requiredFirst: false,
  onlyRequired: false,
  onlyRecommended: false,
  free: false,
  available: false,
  laterRank: false,
  hideSaturated: false,
};
type Filters = typeof emptyFilters;

export function CatalogFilters({
  value: f,
  change,
  pre,
  hasMarks,
  sort,
  notes,
  onSort,
  onNotes,
}: {
  value: Filters;
  change: (v: Filters) => void;
  pre: boolean;
  hasMarks: boolean;
  sort: boolean;
  notes: boolean;
  onSort: () => void;
  onNotes: () => void;
}) {
  const [expanded, setExpanded] = useState(false);
  const toggle = (text: string, active: boolean, onClick: () => void) => (
    <Button size="xs" variant={active ? "filled" : "tonal"} aria-pressed={active} onClick={onClick}>
      {active && <LuCheck aria-hidden="true" />}
      {text}
    </Button>
  );
  const flag = (key: Exclude<keyof Filters, "teacher" | "time">, text: string) =>
    toggle(text, f[key], () =>
      change({ ...f, [key]: !f[key], ...(key === "laterRank" ? { hideSaturated: false } : {}) }),
    );
  const count = Object.values(f).filter(Boolean).length;
  return (
    <section aria-label="本页筛选与排序" className="grid gap-2 border-t border-separator pt-2">
      <div className="flex flex-wrap items-center gap-2">
        <strong className="mr-auto text-sm">本页筛选{count > 0 && " · " + count}</strong>
        {count > 0 && (
          <Button size="xs" variant="text" onClick={() => change(emptyFilters)}>
            清除筛选
          </Button>
        )}
        <Button
          size="xs"
          variant="text"
          aria-expanded={expanded}
          onClick={() => setExpanded(!expanded)}
        >
          {expanded ? "收起筛选" : "教师与时间"}
        </Button>
      </div>
      {expanded && (
        <div className="grid gap-2 sm:grid-cols-2">
          <TextField
            label="本页教师"
            value={f.teacher}
            {...bindField((teacher) => change({ ...f, teacher }))}
          />
          <TextField
            label="本页上课时间"
            placeholder="例如 星期一"
            value={f.time}
            {...bindField((time) => change({ ...f, time }))}
          />
        </div>
      )}
      {!expanded && (f.teacher || f.time) && (
        <p className="text-xs text-muted">
          {[f.teacher && "教师 · " + f.teacher, f.time && "时间 · " + f.time]
            .filter(Boolean)
            .join("　")}
        </p>
      )}
      <div className="flex flex-wrap items-center gap-2">
        {flag("onlyRequired", "仅看必修")}
        {flag("onlyRecommended", "仅本班推荐")}
        {flag("free", "隐藏冲突")}
        {!pre && flag("available", "隐藏已满")}
        {pre && flag("laterRank", "比较第二及以后志愿")}
        {pre && f.laterRank && flag("hideSaturated", "隐藏满一志愿班")}
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-xs text-muted">显示顺序</span>
        {flag("requiredFirst", "必修优先")}
        {hasMarks && (
          <>
            {toggle("外部排序", sort, onSort)}
            {toggle("外部提示", notes, onNotes)}
          </>
        )}
      </div>
      {f.onlyRecommended && (
        <p className="text-xs text-muted">
          按本批次已读取的本班推荐教学班匹配。可切换到“本班推荐”目录查看更多。
        </p>
      )}
    </section>
  );
}
