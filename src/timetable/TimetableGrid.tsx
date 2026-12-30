import type { ReactNode } from "react";
import { PERIOD_BLOCKS, formatMinute, periodLabel, type ClockRange } from "./periods";

export type GridDay = {
  key: string;
  label: string;
  sublabel?: string;
  today?: boolean;
};

export type GridItem = {
  key: string;
  dayIndex: number;
  /** 没有可靠时刻的节次仍保留在当天列底部。 */
  clock?: ClockRange;
  content: ReactNode;
};

type Timed = GridItem & { clock: ClockRange };
type Placement = Timed & { lane: number; lanes: number };

/** 相交的区间共享列宽，结束时刻恰好相接时允许复用同一列。 */
export function layoutDay(items: Timed[]) {
  const placed: Placement[] = [];
  const ends: number[] = [];
  let groupStart = 0;
  const finish = () => {
    for (let i = groupStart; i < placed.length; i++) placed[i].lanes = ends.length;
    groupStart = placed.length;
    ends.length = 0;
  };
  for (const item of [...items].sort(
    (a, b) => a.clock[0] - b.clock[0] || b.clock[1] - a.clock[1],
  )) {
    const [start, end] = item.clock;
    if (ends.every((t) => t <= start)) finish();
    const free = ends.findIndex((t) => t <= start);
    const lane = free < 0 ? ends.length : free;
    ends[lane] = end;
    placed.push({ ...item, lane, lanes: 1 });
  }
  finish();
  return placed;
}

export function TimetableGrid({ days, items }: { days: GridDay[]; items: GridItem[] }) {
  const timed = items.filter((i): i is Timed => !!i.clock);
  const first = PERIOD_BLOCKS[0].startMinute;
  const last = PERIOD_BLOCKS[PERIOD_BLOCKS.length - 1].endMinute;
  const start = Math.min(first, ...timed.map((i) => i.clock[0]));
  const end = Math.max(last, ...timed.map((i) => i.clock[1]));
  const range = end - start;
  const bounds = ([a, b]: ClockRange) => ({
    top: ((a - start) * 100) / range + "%",
    height: ((b - a) * 100) / range + "%",
  });
  const unknown = items.filter((i) => !i.clock);
  const breaks = [
    ...PERIOD_BLOCKS.map(
      (r, i) => [i ? PERIOD_BLOCKS[i - 1].endMinute : start, r.startMinute] as ClockRange,
    ),
    [last, end] as ClockRange,
  ].filter(([a, b]) => b > a);
  return (
    <div
      className="grid gap-px overflow-hidden rounded-inner border border-separator bg-separator"
      style={{ gridTemplateColumns: `2.75rem repeat(${days.length},minmax(0,1fr))` }}
    >
      <div className="grid place-items-center bg-surface py-3 text-[10px] text-muted">节次</div>
      {days.map((day) => (
        <div
          key={day.key}
          className={`flex min-w-0 flex-col items-center justify-center py-1 text-[11px] font-medium lg:text-xs ${day.today ? "bg-accent-soft text-primary" : "bg-surface"}`}
        >
          {day.label}
          {day.sublabel && (
            <span className="text-[10px] tabular-nums" aria-hidden="true">
              {day.sublabel}
            </span>
          )}
        </div>
      ))}
      <div
        className="relative bg-surface text-center text-[10px] tabular-nums text-muted"
        style={{ height: range / 12 + "rem" }}
      >
        {PERIOD_BLOCKS.map((row) => (
          <div
            key={row.id}
            className="absolute inset-x-0 flex flex-col justify-center border-t border-separator"
            style={bounds([row.startMinute, row.endMinute])}
          >
            <span>{periodLabel(row)}</span>
            <span className="text-[9px]">{formatMinute(row.startMinute)}</span>
          </div>
        ))}
        {breaks.map(([a, b]) => (
          <div
            key={a}
            className="absolute inset-x-0 flex flex-col justify-between bg-default text-[9px]"
            style={bounds([a, b])}
          >
            {b - a >= 25 && (
              <>
                <span>{formatMinute(a)}</span>
                {b === end && <span>{formatMinute(b)}</span>}
              </>
            )}
          </div>
        ))}
      </div>
      {days.map((day, index) => (
        <div key={day.key} className="relative min-w-0 bg-surface">
          {PERIOD_BLOCKS.map((row) => (
            <div
              key={row.id}
              aria-hidden="true"
              className="absolute inset-x-0 border-t border-separator"
              style={bounds([row.startMinute, row.endMinute])}
            />
          ))}
          {breaks.map((clock) => (
            <div
              key={clock[0]}
              aria-hidden="true"
              className="absolute inset-x-0 bg-default"
              style={bounds(clock)}
            />
          ))}
          {layoutDay(timed.filter((i) => i.dayIndex === index)).map((item) => (
            <div
              key={item.key}
              data-start={item.clock[0]}
              data-end={item.clock[1]}
              className="absolute flex min-w-0 flex-col overflow-hidden px-px"
              style={{
                ...bounds(item.clock),
                left: (item.lane * 100) / item.lanes + "%",
                width: 100 / item.lanes + "%",
              }}
            >
              {item.content}
            </div>
          ))}
        </div>
      ))}
      {unknown.length > 0 && (
        <>
          <div className="grid place-items-center bg-surface text-center text-[10px] text-muted">
            时刻待定
          </div>
          {days.map((day, index) => (
            <div key={day.key} className="flex min-w-0 flex-col gap-1 bg-surface p-px">
              {unknown
                .filter((i) => i.dayIndex === index)
                .map((i) => (
                  <div key={i.key} className="flex min-h-20 flex-col">
                    {i.content}
                  </div>
                ))}
            </div>
          ))}
        </>
      )}
    </div>
  );
}
