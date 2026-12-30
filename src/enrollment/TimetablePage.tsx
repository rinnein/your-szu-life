import { useState } from "react";
import { createPortal } from "react-dom";
import { Button, Dialog } from "material/react";
import { TimetableGrid } from "../timetable/TimetableGrid";
import { courseTone } from "../timetable/colors";
import { standardRows, clockLabel } from "../timetable/periods";
import { placeInGrid, formatWeeks } from "../timetable/merge";
import { useCacheMode } from "./view-mode";
import { useEnrollment } from "./use-enrollment";
import { Choice } from "./shared";
import { overlapLabel, conflicts, timetable, type Course, type Snapshot, type Slot } from "./model";
import { volunteerChoices } from "./VolunteerPlan";
import { sameCourse } from "./course-groups";

const days = Array.from("一二三四五六日", (d, i) => ({ key: String(i + 1), label: "周" + d }));
export default function TimetablePage() {
  const cache = useCacheMode();
  const { snapshot } = useEnrollment(cache);
  return snapshot ? <Schedule state={snapshot} /> : null;
}

export function Schedule({ state: s, trial }: { state: Snapshot; trial?: Course }) {
  const [week, setWeek] = useState("all");
  const [day, setDay] = useState("all");
  const [confirmed, setConfirmed] = useState(false);
  const [active, setActive] = useState<string>();
  const pre = s.stage === "preselect";
  const selected = s.selected.filter((c) => !pre || !c.rank);
  const choices = pre && !confirmed ? volunteerChoices(s) : [];
  const base = [...selected, ...choices].filter(
    (c) => !trial || (pre ? c.id !== trial.id : !sameCourse(c, trial)),
  );
  const data = timetable(trial ? [trial, ...base] : base, confirmed ? [] : s.tasks);
  const slots = data.slots.filter(
    (a) =>
      (week === "all" || a.weeks.includes(Number(week))) &&
      (day === "all" || a.day === Number(day)),
  );
  const isSelected = (c: Course) => selected.some((x) => x.id === c.id);
  const status = (c: Course) =>
    isSelected(c)
      ? "已选"
      : c.id === trial?.id
        ? "试排"
        : pre && c.rank
          ? "志愿" + c.rank
          : s.tasks.some((t) => t.course.id === c.id && !t.enabled)
            ? "已暂停"
            : "待抢";
  const clashes = (a: Slot) =>
    slots.filter((b) => conflicts(a, b) && !sameCourse(a.course, b.course));
  const count = slots.filter((a) => clashes(a).length).length;
  const extras: Slot[] = [];
  const groups = placeInGrid(
    slots.flatMap((slot) => {
      const rows = standardRows(slot.start, slot.end, slot.clock);
      if (!rows) {
        extras.push(slot);
        return [];
      }
      return [{ slot, dayIndex: day === "all" ? slot.day - 1 : 0, ...rows }];
    }),
  );
  const weekLabel = (weeks: number[]) => {
    if (weeks.length === 30) return "全部周次";
    if (weeks.length >= 3 && weeks.every((w, i) => w === weeks[0] + i * 2))
      return (
        weeks[0] + "–" + weeks[weeks.length - 1] + "周（" + (weeks[0] % 2 ? "单" : "双") + "）"
      );
    return formatWeeks(weeks);
  };
  const card = (a: Slot, i: number, extra = false) => {
    const c = a.course,
      tone = courseTone(c.name);
    const solid = isSelected(c);
    const time = a.clock ? clockLabel(a.clock) : a.start + "–" + a.end + "节";
    return (
      <button
        key={i}
        type="button"
        data-selection={solid ? "confirmed" : "expected"}
        onClick={() => setActive(c.id)}
        className={`flex flex-1 flex-col gap-0.5 rounded-md text-left leading-tight [overflow-wrap:anywhere] ${extra ? "p-3 text-sm" : "p-1 text-[11px] lg:text-xs"} ${tone.bar} ${solid ? "border-l-[3px] " + tone.soft : "border border-dashed bg-transparent text-muted"} ${c.id === trial?.id ? "ring-2 ring-inset ring-primary" : ""}`}
      >
        {extra && (
          <span>
            {days[a.day - 1].label} {time} · {weekLabel(a.weeks)}
          </span>
        )}
        <span className="font-semibold">
          {c.name}
          {extra && c.teacher && " · " + c.teacher}
        </span>
        <span className="text-[10px]">{status(c)}</span>
        {clashes(a).length > 0 && <strong className="text-danger">冲突</strong>}
        {!extra && (
          <span className={day === "all" ? "hidden md:block" : ""}>
            {c.teacher}
            {" · " + time}
          </span>
        )}
        {day !== "all" && <span>{c.schedule}</span>}
      </button>
    );
  };
  const items = groups.map(({ entries, dayIndex, startRow, span }) => ({
    key: dayIndex + "-" + startRow,
    dayIndex,
    startRow,
    span,
    content: (
      <div className="flex h-full flex-col gap-1">
        {entries.map(({ slot }, i) => card(slot, i))}
      </div>
    ),
  }));
  const focus = slots.filter((a) => a.course.id === active);
  const course = focus[0]?.course;
  return (
    <section aria-label="选课期间课表" className="grid min-w-0 gap-3">
      <div className="grid grid-cols-2 gap-2">
        <Choice
          label="显示周次"
          value={week}
          onChange={setWeek}
          items={[
            { id: "all", label: "全部周次" },
            ...Array.from({ length: 30 }, (_, i) => ({
              id: String(i + 1),
              label: `第 ${i + 1} 周`,
            })),
          ]}
        />
        <Choice
          label="查看范围"
          value={day}
          onChange={setDay}
          items={[
            { id: "all", label: "整周" },
            ...days.map((d) => ({ id: d.key, label: d.label })),
          ]}
        />
      </div>
      <div className="flex flex-wrap items-center justify-between gap-2 text-sm">
        <span role="status">
          {slots.length} 个上课时段{" "}
          {count > 0 && <strong className="text-danger"> · {count} 个时段有冲突</strong>}
        </span>
        <Button
          size="xs"
          variant={confirmed ? "tonal" : "text"}
          aria-pressed={confirmed}
          onClick={() => setConfirmed(!confirmed)}
        >
          {confirmed ? "显示期望课程" : "隐藏期望课程"}
        </Button>
      </div>
      <div className="flex flex-wrap items-center gap-3 text-xs">
        <span className="flex items-center gap-1">
          <i className="size-3 rounded-sm bg-primary" />
          已选上
        </span>
        <span className="flex items-center gap-1 text-muted">
          <i className="size-3 rounded-sm border border-dashed border-primary" />
          期望选上（志愿、抢课或试排）
        </span>
      </div>
      {trial && (
        <p className="text-sm text-primary">
          试排 {trial.name} · {trial.teacher} · {trial.schedule || "时间待定"}
          {!pre &&
            selected.some((c) => sameCourse(c, trial) && c.id !== trial.id) &&
            "（已替换原班预览）"}
        </p>
      )}
      {extras.length > 0 && (
        <section aria-label="其他时段" className="grid gap-2">
          <h3 className="text-sm font-medium">其他时段</h3>
          {extras.map((slot, i) => card(slot, i, true))}
        </section>
      )}
      {items.length ? (
        <TimetableGrid
          flexible
          days={days.filter((d) => day === "all" || day === d.key)}
          items={items}
        />
      ) : extras.length ? null : (
        <p className="py-6 text-center text-muted">当前范围没有排课</p>
      )}
      {data.unscheduled.length > 0 && (
        <div className="grid gap-2 text-sm">
          <strong>尚未排入课表</strong>
          {data.unscheduled.map((c) => (
            <p
              key={c.id}
              className={
                isSelected(c)
                  ? "rounded-lg bg-accent-soft p-2"
                  : "rounded-lg border border-dashed border-separator p-2 text-muted"
              }
            >
              {status(c)} · {c.name} · {c.teacher} · {c.schedule || "时间待定"}
            </p>
          ))}
        </div>
      )}
      {course &&
        createPortal(
          <Dialog open headline={course.name} onClose={() => setActive(undefined)}>
            <div className="grid gap-3 text-sm">
              <p>
                {status(course)} · {course.code} · {course.section} · {course.teacher}
              </p>
              <p>{course.schedule}</p>
              {course.note && <p>{course.note}</p>}
              {focus.flatMap((a) =>
                clashes(a).map((b) => (
                  <p
                    key={JSON.stringify([
                      a.day,
                      a.start,
                      a.clock,
                      b.course.id,
                      b.start,
                      b.clock,
                      b.weeks,
                    ])}
                    className="text-danger"
                  >
                    与 {b.course.name}（{b.course.teacher}）冲突 · {days[a.day - 1].label}{" "}
                    {overlapLabel(a, b)} ·{" "}
                    {formatWeeks(
                      a.weeks.filter(
                        (w) => b.weeks.includes(w) && (week === "all" || Number(week) === w),
                      ),
                    )}
                  </p>
                )),
              )}
              <Button onClick={() => setActive(undefined)}>关闭</Button>
            </div>
          </Dialog>,
          document.body,
        )}
    </section>
  );
}
