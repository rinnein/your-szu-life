import rows from "../../periods.json";

export type PeriodRow = {
  id: string;
  period: "上午" | "下午" | "晚上";
  session: string;
  time: string;
  /** 当天分钟数，用于与考勤课次匹配。大课间没有节次。 */
  startMinute: number;
  endMinute: number;
  periods: number[];
};

// 深圳大学教务部标准作息，数据在仓库根 periods.json，前后端共用。
export const PERIOD_ROWS: readonly PeriodRow[] = rows as unknown as readonly PeriodRow[];

/** 有具体节次的作息块（本周网格的行）。 */
export const PERIOD_BLOCKS: readonly PeriodRow[] = PERIOD_ROWS.filter(
  (row) => row.periods.length > 0,
);

export function periodLabel(row: PeriodRow): string {
  if (row.periods.length === 0) return row.session;
  const first = row.periods[0];
  const last = row.periods[row.periods.length - 1];
  return first === last ? `第${first}节` : `第${first}–${last}节`;
}

export function rowTimeLabel(row: PeriodRow): string {
  return `${formatMinute(row.startMinute)}–${formatMinute(row.endMinute)}`;
}

export function formatMinute(total: number): string {
  const hours = Math.floor(total / 60);
  const minutes = total % 60;
  return `${String(hours).padStart(2, "0")}:${String(minutes).padStart(2, "0")}`;
}

export function minuteOfDay(ms: number): number {
  const date = new Date(ms);
  return date.getHours() * 60 + date.getMinutes();
}

/**
 * 把考勤课次映射到作息块。
 *
 * 上课时间按「开始时刻」匹配到最近的作息块（±15 分钟），结束时刻用来推算
 * 跨越了几个节次（±20 分钟）。一门 08:30–10:05 的课会落在第 1 节行，
 * 标签显示「第1–2节」；完全匹配不到时返回 undefined，由页面放进「其他时段」。
 */
export type SessionSlot = {
  row: PeriodRow;
  periods: number[];
  periodLabel: string;
  timeLabel: string;
};

export function slotForSession(startMs: number, endMs: number): SessionSlot | undefined {
  const start = minuteOfDay(startMs);
  const end = minuteOfDay(endMs);
  let row: PeriodRow | undefined;
  let best = Number.POSITIVE_INFINITY;
  for (const block of PERIOD_BLOCKS) {
    const distance = Math.abs(block.startMinute - start);
    if (distance <= 15 && distance < best) {
      row = block;
      best = distance;
    }
  }
  if (!row) return undefined;

  let endRow: PeriodRow | undefined;
  best = Number.POSITIVE_INFINITY;
  for (const block of PERIOD_BLOCKS) {
    const distance = Math.abs(block.endMinute - end);
    if (distance <= 20 && distance < best) {
      endRow = block;
      best = distance;
    }
  }

  if (!endRow || end <= start || endRow.endMinute <= row.startMinute) return undefined;
  const first = row.periods[0];
  const last = Math.max(first, endRow.periods[endRow.periods.length - 1]);
  const periods = Array.from({ length: last - first + 1 }, (_, index) => first + index);
  return {
    row,
    periods,
    periodLabel: first === last ? `第${first}节` : `第${first}–${last}节`,
    timeLabel: `${formatMinute(start)}–${formatMinute(end)}`,
  };
}

export function periodRowForPeriod(period: number): PeriodRow | undefined {
  return PERIOD_BLOCKS.find((row) => row.periods.includes(period));
}

/** 节次在作息网格里的行下标（0 = 第一节所在行）。 */
export function rowIndexForPeriod(period: number): number | undefined {
  const index = PERIOD_BLOCKS.findIndex((row) => row.periods.includes(period));
  return index < 0 ? undefined : index;
}

export type ClockRange = [number, number];

export function periodClock(start: number, end: number): ClockRange | undefined {
  const first = periodRowForPeriod(start),
    last = periodRowForPeriod(end);
  return first && last && start <= end ? [first.startMinute, last.endMinute] : undefined;
}

export function clockLabel([start, end]: ClockRange) {
  return `${formatMinute(start)}–${formatMinute(end)}`;
}

export function standardRows(start: number, end: number, clock?: ClockRange) {
  const first = rowIndexForPeriod(start),
    last = rowIndexForPeriod(end);
  if (clock) {
    const a = PERIOD_BLOCKS.findIndex((row) => row.startMinute === clock[0]);
    const b = PERIOD_BLOCKS.findIndex((row) => row.endMinute === clock[1]);
    return a >= 0 && b >= a ? { startRow: a, endRow: b } : undefined;
  }
  return first !== undefined && last !== undefined && start <= end
    ? { startRow: first, endRow: last }
    : undefined;
}
