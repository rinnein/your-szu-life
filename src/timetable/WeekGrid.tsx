import { useEffect, useMemo, useState } from "react";
import { Button } from "material/react";
import { LuChevronLeft, LuChevronRight } from "react-icons/lu";
import { useLogicalNavigation } from "../logical-navigation";
import type { SemesterCourse, TimetableSession } from "./types";
import { minuteOfDay, slotForSession } from "./periods";
import {
  addDays,
  datesOfWeek,
  formatClock,
  isPendingCheckin,
  localDateKey,
  nextSessionKey,
  sessionLocation,
  sessionStatus,
  shortDateLabel,
  signinRoute,
  startOfWeek,
  teacherFor,
  todayKey,
  weekdayLabel,
} from "./merge";
import { useNow } from "./use-now";
import { SessionCell } from "./SessionCell";
import { SessionDetailDialog } from "./SessionDetailDialog";
import { TimetableGrid, type GridDay, type GridItem } from "./TimetableGrid";

type Props = {
  sessions: TimetableSession[];
  semesterCourses: SemesterCourse[];
  initialDate?: Date;
};

/**
 * 本周视图：作息 × 星期的网格。
 *
 * 列是一周七天，行是作息表里的每一节课，没有课的格子留空；列宽随容器均分，
 * 窄屏也能一屏看完一周，不需要横向滚动。完整的教师/时间/签到信息在点击
 * 课程格后弹出的详情里。
 */
export function WeekGrid({ sessions, semesterCourses, initialDate }: Props) {
  const navigation = useLogicalNavigation();
  const now = useNow();
  const [weekStart, setWeekStart] = useState(() => startOfWeek(initialDate ?? new Date()));
  const [active, setActive] = useState<TimetableSession | null>(null);

  useEffect(() => {
    if (initialDate) setWeekStart(startOfWeek(initialDate));
  }, [initialDate]);

  const dates = useMemo(() => datesOfWeek(weekStart), [weekStart]);
  const dayKeys = useMemo(() => dates.map(localDateKey), [dates]);
  const today = todayKey();

  const days: GridDay[] = useMemo(
    () =>
      dates.map((date, index) => ({
        key: dayKeys[index],
        label: weekdayLabel(date),
        sublabel: shortDateLabel(date),
        today: dayKeys[index] === today,
      })),
    [dates, dayKeys, today],
  );

  const bounds = useMemo(() => {
    if (sessions.length === 0) return undefined;
    const starts = sessions.map((session) => session.startMs);
    const ends = sessions.map((session) => session.endMs);
    return {
      min: startOfWeek(new Date(Math.min(...starts))),
      max: startOfWeek(new Date(Math.max(...ends))),
    };
  }, [sessions]);

  const thisWeek = startOfWeek(new Date());
  const canPrev = !bounds || weekStart > bounds.min;
  const canNext = !bounds || weekStart < bounds.max;
  const hasCurrent = sessions.some((session) => session.startMs <= now && now < session.endMs);
  const nextKey = hasCurrent ? undefined : nextSessionKey(sessions, now);

  const items: GridItem[] = sessions.flatMap((session, i) => {
    const dayIndex = dayKeys.indexOf(session.date);
    if (dayIndex < 0) return [];
    const start = minuteOfDay(session.startMs);
    const end =
      localDateKey(new Date(session.endMs)) === session.date ? minuteOfDay(session.endMs) : 1440;
    return [
      {
        key: String(i),
        dayIndex,
        clock: end > start ? [start, end] : undefined,
        content: (
          <SessionCell
            title={session.courseName}
            location={sessionLocation(session)}
            teacher={teacherFor(session, semesterCourses)}
            timeLabel={formatClock(session.startMs) + "–" + formatClock(session.endMs)}
            checkin={session.checkin}
            status={sessionStatus(session, now, nextKey)}
            span={Math.max(1, Math.round((end - start) / 45))}
            onClick={() => setActive(session)}
          />
        ),
      },
    ];
  });

  return (
    <div className="grid gap-3" data-testid="week-grid">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-1">
          <Button
            variant="text"
            disabled={!canPrev}
            onClick={() => setWeekStart(addDays(weekStart, -7))}
            aria-label="上一周"
          >
            <LuChevronLeft aria-hidden="true" />
          </Button>
          <Button
            variant="text"
            disabled={weekStart.getTime() === thisWeek.getTime()}
            onClick={() => setWeekStart(thisWeek)}
          >
            本周
          </Button>
          <Button
            variant="text"
            disabled={!canNext}
            onClick={() => setWeekStart(addDays(weekStart, 7))}
            aria-label="下一周"
          >
            <LuChevronRight aria-hidden="true" />
          </Button>
          <span className="ml-1 text-sm text-muted tabular-nums">
            {shortDateLabel(dates[0])} – {shortDateLabel(dates[6])}
          </span>
        </div>
      </div>

      <TimetableGrid days={days} items={items} />

      {sessions.length === 0 && (
        <p className="text-sm text-muted">
          考勤课表中还没有课程。请先在「签到」页刷新 SZU 课表，再回到这里查看。
        </p>
      )}

      <SessionDetailDialog
        open={active !== null}
        title={active?.courseName ?? ""}
        periodLabel={active ? slotForSession(active.startMs, active.endMs)?.periodLabel : undefined}
        timeLabel={
          active ? `${formatClock(active.startMs)}–${formatClock(active.endMs)}` : undefined
        }
        teacher={active ? teacherFor(active, semesterCourses) : undefined}
        location={active ? sessionLocation(active) : undefined}
        checkin={active?.checkin ?? "none"}
        onClose={() => setActive(null)}
        onSignin={
          active
            ? () => {
                const target = signinRoute(
                  active,
                  active.checkin,
                  isPendingCheckin(active.checkin),
                );
                if (target) void navigation.push(target);
              }
            : undefined
        }
      />
    </div>
  );
}
