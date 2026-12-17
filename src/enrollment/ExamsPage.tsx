import { useCallback, useEffect, useMemo, useRef } from "react";
import { Button, Card } from "material/react";
import { LuCalendarPlus, LuClock, LuMapPin, LuRefreshCw, LuUser } from "react-icons/lu";
import { PageShell, SkeletonTable, StatCard } from "../components";
import { Chip, toast } from "../ui";
import { useEnrollment } from "./use-enrollment";
import { Choice, ModuleHeader, OperationError } from "./shared";
import type { ExamItem, ExamReport } from "./model";

const displayNumber = (value: number | null | undefined) =>
  value == null || !Number.isFinite(value) ? "—" : String(Math.round(value * 100) / 100);

function formatLocation(item: ExamItem) {
  if (!item.location) return item.roomCode || "地点待定";
  if (!item.roomCode || item.location.includes(item.roomCode)) return item.location;
  return `${item.location}（${item.roomCode}）`;
}

function formatDateTime(item: ExamItem) {
  if (item.displayTime) return item.displayTime;
  if (item.date && item.startTime) {
    return item.endTime
      ? `${item.date} ${item.startTime}-${item.endTime}`
      : `${item.date} ${item.startTime}`;
  }
  return "时间待定";
}

function monthDay(date: string) {
  const parts = date.split("-");
  return parts.length >= 3 ? `${parts[1]}-${parts[2]}` : date;
}

function examEnded(item: ExamItem, now: number) {
  return item.endAt != null && item.endAt <= now;
}

function examHasTime(item: ExamItem) {
  return item.startAt != null && item.endAt != null;
}

type CalendarResult = { count: number; term: string; path: string };

export default function ExamsPage() {
  const { snapshot: s, run, pending, errors } = useEnrollment();
  const report: ExamReport | null = s?.exams ?? null;
  const loading = !!pending.exams;
  const calendarPending = !!pending.calendar;
  const autoFor = useRef<string | undefined>(undefined);
  const now = Date.now();

  const load = useCallback(
    (term?: string, refresh = false) => {
      void run({ type: "exams", term, refresh });
    },
    [run],
  );

  useEffect(() => {
    const student = s?.context.student;
    if (!s || report || loading || !student || autoFor.current === student) return;
    autoFor.current = student;
    load();
  }, [s, report, loading, load]);

  const terms = report?.terms ?? [];
  const items = useMemo(() => report?.items ?? [], [report]);
  const upcoming = useMemo(() => items.filter((item) => !examEnded(item, now)), [items, now]);
  const upcomingWithTime = useMemo(() => upcoming.filter((item) => examHasTime(item)), [upcoming]);
  const nextExam = useMemo(
    () => upcomingWithTime.slice().sort((a, b) => (a.startAt ?? 0) - (b.startAt ?? 0))[0],
    [upcomingWithTime],
  );

  const switchTerm = (term: string) => {
    if (!term || term === report?.termId || loading) return;
    load(term);
  };

  const addToCalendar = async (ids?: string[]) => {
    const result = await run<CalendarResult>({ type: "openCalendar", ids }, "calendar");
    if (result?.count) {
      toast.success(`已生成 ${result.count} 个考试日程`, {
        description: "已在系统日历中打开，请确认导入",
      });
    }
  };

  return (
    <PageShell>
      <ModuleHeader
        title="考试安排"
        description="教务考试时间、考场与座位，支持一键添加到系统日历"
        actions={
          <>
            <Button
              size="xs"
              variant="tonal"
              disabled={loading}
              onClick={() => load(report?.termId, true)}
            >
              <LuRefreshCw aria-hidden="true" />
              刷新
            </Button>
            <Button
              size="xs"
              variant="filled"
              disabled={upcomingWithTime.length === 0 || calendarPending}
              onClick={() => void addToCalendar()}
            >
              <LuCalendarPlus aria-hidden="true" />
              添加到日历
            </Button>
          </>
        }
      />

      <div className="mx-auto grid w-full max-w-[1200px] min-w-0 gap-5">
        <OperationError message={errors.exams} onRetry={() => load(report?.termId, true)} />
        <OperationError message={errors.calendar} />
        {!report ? (
          <Card variant="outlined">
            <div className="grid min-h-[380px] place-content-center justify-items-center gap-4 p-6 text-center">
              {loading ? (
                <div className="w-full" role="status" aria-label="正在加载考试安排">
                  <SkeletonTable rows={4} cols={3} />
                </div>
              ) : (
                <>
                  <h2 className="text-lg font-semibold">还没有考试安排</h2>
                  <p className="max-w-md text-sm text-muted">
                    应用会通过统一认证自动访问教务系统查询考试安排。如果统一认证已失效，请重新登录应用后再试；已有缓存会保留。
                  </p>
                  <Button variant="filled" onClick={() => load()}>
                    查询考试安排
                  </Button>
                </>
              )}
            </div>
          </Card>
        ) : (
          <>
            <div className="grid w-full min-w-0 gap-3 sm:grid-cols-2 lg:grid-cols-4">
              <StatCard
                label="已安排考试"
                value={items.length}
                unit="场"
                description="当前学期已公布时间地点"
                color="brand"
              />
              <StatCard
                label="待考"
                value={upcoming.length}
                unit="场"
                description="尚未结束的考试"
              />
              <StatCard
                label="未安排课程"
                value={report.unscheduled.length}
                unit="门"
                description="尚未公布考试时间"
              />
              <StatCard
                label="最近一场"
                value={nextExam ? monthDay(nextExam.date) : "—"}
                description={nextExam ? nextExam.courseName : "暂无待考安排"}
              />
            </div>

            <Card variant="outlined">
              <div className="grid gap-4 p-4">
                <div className="flex flex-wrap items-end justify-between gap-3">
                  <div className="w-64 max-w-full">
                    <Choice
                      label="学期"
                      value={report.termId}
                      onChange={switchTerm}
                      items={
                        terms.length > 0
                          ? terms.map((term) => ({ id: term.id, label: term.name }))
                          : [{ id: report.termId, label: report.termName }]
                      }
                      disabled={loading}
                    />
                  </div>
                  <p className="text-xs text-muted">
                    缓存更新于 {new Date(report.updatedAt).toLocaleString()}
                  </p>
                </div>
              </div>
            </Card>

            {items.length === 0 && report.unscheduled.length === 0 ? (
              <Card variant="outlined">
                <div className="grid min-h-[200px] place-content-center justify-items-center gap-2 p-6 text-center">
                  <h2 className="text-base font-semibold">本学期暂无考试安排</h2>
                  <p className="text-sm text-muted">请切换学期或稍后刷新查看。</p>
                </div>
              </Card>
            ) : null}

            {items.length > 0 && (
              <div className="grid gap-3">
                {items.map((item) => {
                  const ended = examEnded(item, now);
                  const hasTime = examHasTime(item);
                  const title = item.courseName || item.examName || "考试";
                  const details = [
                    item.teacher ? `监考 ${item.teacher}` : "",
                    item.college,
                    item.credits != null ? `${displayNumber(item.credits)} 学分` : "",
                    item.examNo ? `考场号 ${item.examNo}` : "",
                  ].filter(Boolean);
                  return (
                    <Card key={item.id} variant="outlined" aria-label={`${title}考试安排`}>
                      <div className="grid gap-3 p-4">
                        <div className="flex flex-wrap items-start justify-between gap-3">
                          <div className="grid min-w-0 gap-1">
                            <div className="flex flex-wrap items-center gap-2">
                              <h3 className="text-base font-semibold">{title}</h3>
                              {item.examName && item.examName !== title && (
                                <Chip size="sm" color="accent" variant="soft">
                                  {item.examName}
                                </Chip>
                              )}
                              {ended && (
                                <Chip size="sm" color="default" variant="soft">
                                  已结束
                                </Chip>
                              )}
                            </div>
                            {(item.courseCode || item.arrangeMode) && (
                              <p className="text-xs text-muted">
                                {[item.courseCode, item.arrangeMode].filter(Boolean).join(" · ")}
                              </p>
                            )}
                          </div>
                          {!ended && hasTime && (
                            <Button
                              size="xs"
                              variant="tonal"
                              disabled={calendarPending}
                              onClick={() => void addToCalendar([item.id])}
                              aria-label={`将${title}添加到系统日历`}
                            >
                              <LuCalendarPlus aria-hidden="true" />
                              添加到日历
                            </Button>
                          )}
                        </div>
                        <div className="grid gap-2 sm:grid-cols-2">
                          <div className="flex items-start gap-2 text-sm">
                            <LuClock className="mt-0.5 shrink-0 text-primary" aria-hidden="true" />
                            <span className={ended ? "text-muted" : undefined}>
                              {formatDateTime(item)}
                            </span>
                          </div>
                          <div className="flex items-start gap-2 text-sm">
                            <LuMapPin className="mt-0.5 shrink-0 text-primary" aria-hidden="true" />
                            <span>
                              {formatLocation(item)}
                              {item.seatNo ? ` · 座位 ${item.seatNo}` : ""}
                            </span>
                          </div>
                        </div>
                        {details.length > 0 && (
                          <div className="flex items-start gap-2 text-xs text-muted">
                            <LuUser className="mt-0.5 shrink-0" aria-hidden="true" />
                            <span>{details.join(" · ")}</span>
                          </div>
                        )}
                      </div>
                    </Card>
                  );
                })}
              </div>
            )}

            {report.unscheduled.length > 0 && (
              <Card variant="outlined">
                <div slot="headline">未安排考试</div>
                <div slot="subhead">以下课程尚未公布考试时间与地点</div>
                <div className="grid gap-2 p-4 pt-0">
                  {report.unscheduled.map((course) => (
                    <div
                      key={`${course.courseCode}:${course.section}:${course.courseName}`}
                      className="flex flex-wrap items-center justify-between gap-2 rounded-inner border border-outline-variant/60 p-3"
                    >
                      <div className="min-w-0">
                        <p className="text-sm font-medium">{course.courseName}</p>
                        <p className="text-xs text-muted">
                          {[
                            course.courseCode,
                            course.teacher,
                            course.credits != null ? `${displayNumber(course.credits)} 学分` : "",
                          ]
                            .filter(Boolean)
                            .join(" · ")}
                        </p>
                      </div>
                      <Chip size="sm" color="warning" variant="soft">
                        待安排
                      </Chip>
                    </div>
                  ))}
                </div>
              </Card>
            )}
          </>
        )}
      </div>
    </PageShell>
  );
}
