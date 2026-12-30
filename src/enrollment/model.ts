import { periodClock, clockLabel, type ClockRange } from "../timetable/periods";
export type Mode = "campus" | "webvpn";
export type Gear = "low" | "medium" | "high" | "ultra";
export type CourseMark = {
  id: string;
  code: string;
  teacher: string;
  color?: "green" | "blue" | "orange" | "red" | "purple" | null;
  note?: string | null;
};
export type Campus = { code: string; name: string };
export type ResearchReviewSource = {
  title: string;
  url: string;
  kind: "official" | "student_report" | "other";
};
export type ResearchReview = {
  summary: string;
  sources: ResearchReviewSource[];
  insufficientEvidence: boolean;
};
export type ResearchClassReview = {
  code: string;
  teacher: string;
  review: ResearchReview;
};
export type Course = {
  nature?: string;
  recommended?: boolean;
  id: string;
  code: string;
  name: string;
  teacher: string;
  category: string;
  credits: number | null;
  schedule: string;
  capacity: number | null;
  remaining: number | null;
  campus: string;
  mainSelect: boolean | null;
  hasTest: boolean;
  testIds: string[];
  rank?: number | null;
  firstCount?: number | null;
  isMooc?: boolean;
  conflict?: boolean;
  teachingCampuses?: Campus[];
  section?: string;
  note?: string;
};
export type Task = {
  id: string;
  course: Course;
  oldCourse: Course | null;
  threshold: number;
  group: string | null;
  priority: number;
  gear: Gear;
  failures: number;
  phase: string;
  message: string;
  enabled: boolean;
  pending: unknown;
  startedAt: number | null;
};
export type Academic = {
  summary: Record<string, unknown>[];
  modules: { module: Record<string, unknown>; courses: Record<string, unknown>[] }[];
  calculatedAt: string;
  updatedAt: number;
};
/** 一条课程成绩（eHall 成绩查询）。 */
export type GradeItem = {
  termId: string;
  termName: string;
  courseCode: string;
  courseName: string;
  nature: string;
  credit: number | null;
  earnedCredit: number | null;
  score: string;
  grade: string;
  gradePoint: number | null;
  creditGradePoint: number | null;
  section: string;
  examDate: string;
  valid: boolean;
};
/** 一个学期的成绩汇总。 */
export type GradeTerm = {
  termId: string;
  termName: string;
  selectedCredits: number;
  earnedCredits: number;
  averageGradePoint: number | null;
  percent: number | null;
  itemCount: number;
};
/** 全部成绩与 GPA 汇总，按学期倒序。 */
export type GradeReport = {
  items: GradeItem[];
  terms: GradeTerm[];
  gpa: number | null;
  selectedCredits: number;
  earnedCredits: number;
  itemCount: number;
  updatedAt: number;
};
/** 一条已安排的考试（eHall 考试安排）。 */
export type ExamItem = {
  id: string;
  termId: string;
  courseCode: string;
  courseName: string;
  examName: string;
  date: string;
  startTime: string;
  endTime: string;
  displayTime: string;
  startAt: number | null;
  endAt: number | null;
  location: string;
  roomCode: string;
  seatNo: string;
  examNo: string;
  teacher: string;
  college: string;
  credits: number | null;
  arrangeMode: string;
};
/** 尚未安排考试的课程。 */
export type UnscheduledExam = {
  courseCode: string;
  courseName: string;
  teacher: string;
  section: string;
  credits: number | null;
};
export type ExamTerm = { id: string; name: string };
/** 一个学期的考试安排。 */
export type ExamReport = {
  termId: string;
  termName: string;
  terms: ExamTerm[];
  items: ExamItem[];
  unscheduled: UnscheduledExam[];
  updatedAt: number;
};
export type Snapshot = {
  mode: Mode;
  context: { student: string; term: string; batch: string; campus: string };
  studentCampus?: Campus | null;
  loggedIn: boolean;
  authentication?: "unknown" | "authenticated" | "expired";
  admission?: "unchecked" | "ready" | "restricted" | "initializing" | "unavailable";
  admissionMessage?: string;
  message: string;
  courses: Course[];
  selected: Course[];
  tasks: Task[];
  pins: string[];
  catalogPrefs?: {
    scope: string;
    muted: Course[];
    ranking?: { scope: string; batch: string; entries: CourseMark[] } | null;
    reviews?: {
      groups: Record<string, ResearchReview>;
      classes: Record<string, ResearchClassReview>;
    };
  };
  stage?: "preselect" | "direct" | "unknown";
  batchName?: string;
  manualBatch?: boolean;
  deadline?: string;
  closed?: boolean;
  refreshing?: boolean;
  refreshError?: string;
  plan?: {
    draft: { baseline: Course[]; choices: Course[] } | null;
    reserve: Course[];
    pending: { course: Course; drop: boolean } | null;
    day: string;
    operations: Record<string, number>;
  };
  updatedAt: number | null;
  complete: boolean;
  running: boolean;
  academic: Academic | null;
  grades?: GradeReport | null;
  exams?: ExamReport | null;
  query: { category: string; keyword: string; page: number };
};
export type Probe = { mode: Mode; latency: number | null; needs2fa: boolean; message: string };
export function defaultMode(probes: Probe[]): Mode {
  const available = (mode: Mode) =>
    probes.some((p) => p.mode === mode && p.latency !== null && !p.needs2fa);
  return available("campus") || !available("webvpn") ? "campus" : "webvpn";
}
export const gears: Record<Gear, string> = {
  low: "low · 60秒",
  medium: "medium · 10秒",
  high: "high · 1秒",
  ultra: "ultra · 0.25秒",
};
export function academicMatch(academic: Academic | null, code: string) {
  if (!code) return undefined;
  return academic?.modules
    .flatMap((m) => m.courses.map((c) => ({ ...c, group: m.module }) as Record<string, unknown>))
    .filter((c) => String(c.KCH) === code)
    .sort(
      (a, b) =>
        Number(String(b.SFTG) === "1") - Number(String(a.SFTG) === "1") ||
        Number(String(b.SFXK) === "1") - Number(String(a.SFXK) === "1"),
    )[0];
}
export function academicStatus(row: Record<string, unknown> | undefined) {
  if (!row) return "学业状态未知";
  if (String(row.SFTG) === "1") return "已完成";
  if (String(row.SFXK) === "1") return "已选未完成";
  if (String(row.SFTG) === "2") {
    if (String(row.KCXZDM_DISPLAY) === "必修") return "必修未完成";
    const group = row.group as Record<string, unknown> | undefined;
    if (group && (String(group.SFTG) === "1" || Number(group.WCXF) >= Number(group.YQXF)))
      return "未修 · 课组已满足";
    return "未修 · 课组候选";
  }
  return "学业状态未知";
}
export type Slot = {
  clock?: ClockRange;
  day: number;
  start: number;
  end: number;
  weeks: number[];
  course: Course;
  pending: boolean;
};
export function timetable(
  selected: Course[],
  tasks: Task[],
): { slots: Slot[]; unscheduled: Course[] } {
  const courses = [
    ...selected.map((course) => ({ course, pending: false })),
    ...tasks
      .filter((t) => t.phase !== "completed" && !selected.some((c) => c.id === t.course.id))
      .map((t) => ({ course: t.course, pending: true })),
  ];
  const slots: Slot[] = [];
  const unscheduled: Course[] = [];
  for (const { course, pending } of courses) {
    let found = false;
    const pattern =
      /((?:\d{1,2}(?:\s*[-–—~～至]\s*\d{1,2})?周(?:\s*[（(][单双][）)])?\s*[,，、]?\s*)+)?((?:星期|周)[一二三四五六日天](?:\s*[,，、/&和及]\s*(?:(?:星期|周))?[一二三四五六日天])*)\s*(?:第?\s*(\d{1,2})(?:\s*[-–—~～至]\s*(\d{1,2}))?\s*节)?(?:\s*[（(]?\s*(\d{1,2})[:：](\d{2})\s*[-–—~～至]\s*(\d{1,2})[:：](\d{2}))?/g;
    for (const m of course.schedule.matchAll(pattern)) {
      const start = Number(m[3] ?? 0),
        end = Number(m[4] ?? start);
      const clock: ClockRange | undefined = m[5]
        ? [Number(m[5]) * 60 + Number(m[6]), Number(m[7]) * 60 + Number(m[8])]
        : undefined;
      if (
        clock
          ? Number(m[6]) >= 60 || Number(m[8]) >= 60 || clock[1] >= 1440 || clock[0] >= clock[1]
          : start < 1 || end < start
      )
        continue;
      const weeks: number[] = [];
      if (m[1]) {
        for (const w of m[1].matchAll(
          /(\d{1,2})(?:\s*[-–—~～至]\s*(\d{1,2}))?周(?:\s*[（(]([单双])[）)])?/g,
        )) {
          const first = Number(w[1]),
            last = Number(w[2] ?? w[1]);
          for (let week = first; week <= Math.min(last, 30); week++)
            if (
              week >= 1 &&
              (!w[3] || week % 2 === (w[3] === "单" ? 1 : 0)) &&
              !weeks.includes(week)
            )
              weeks.push(week);
        }
      } else weeks.push(...Array.from({ length: 30 }, (_, i) => i + 1));
      for (const dayName of new Set(m[2].match(/[一二三四五六日天]/g) ?? []))
        slots.push({
          day: Math.min(7, "一二三四五六日天".indexOf(dayName) + 1),
          start,
          end,
          clock,
          weeks,
          course,
          pending,
        });
      found = true;
    }
    if (!found) unscheduled.push(course);
  }
  return { slots, unscheduled };
}
export function overlapLabel(a: Slot, b: Slot) {
  if (a.clock || b.clock) {
    const x = a.clock ?? periodClock(a.start, a.end),
      y = b.clock ?? periodClock(b.start, b.end);
    if (!x || !y) return "";
    const from = Math.max(x[0], y[0]),
      to = Math.min(x[1], y[1]);
    return from < to ? clockLabel([from, to]) : "";
  }
  const from = Math.max(a.start, b.start),
    to = Math.min(a.end, b.end);
  return from <= to ? String(from) + "–" + to + "节" : "";
}

export function conflicts(a: Slot, b: Slot) {
  return (
    a.course.id !== b.course.id &&
    a.day === b.day &&
    !!overlapLabel(a, b) &&
    a.weeks.some((w) => b.weeks.includes(w))
  );
}

export function academicGroups(academic: Academic) {
  const result: (Academic["modules"][number] & { depth: number })[] = [];
  const seen = new Set<string>();
  const visit = (entry: Academic["modules"][number], depth: number) => {
    const id = String(entry.module.KZH);
    if (seen.has(id)) return;
    seen.add(id);
    result.push({ ...entry, depth });
    for (const child of academic.modules)
      if (String(child.module.FKZH) === id) visit(child, depth + 1);
  };
  for (const entry of academic.modules)
    if (!academic.modules.some((p) => String(p.module.KZH) === String(entry.module.FKZH)))
      visit(entry, 0);
  for (const entry of academic.modules) visit(entry, 0);
  return result;
}

export function nearSchoolRestart(now = Date.now()) {
  const minute = (((Math.floor(now / 60000) + 480) % 1440) + 1440) % 1440;
  return [16 * 60, 20 * 60].some((t) => minute >= t - 2 && minute <= t + 6);
}
