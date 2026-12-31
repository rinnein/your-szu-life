import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useSearch } from "@tanstack/react-router";
import { createPortal } from "react-dom";
import { Schedule } from "./TimetablePage";
import { Dialog, Card, TextField, Button } from "material/react";
import { bindField, toast } from "../ui";
import { LuExternalLink, LuPin, LuSearch, LuRefreshCw } from "react-icons/lu";
import { openPublicUrl } from "../app-content/external";
import { EmptyState } from "../components";
import { useCacheMode, canSelect } from "./view-mode";
import { useEnrollment } from "./use-enrollment";
import { Choice, CourseCampusWarning, OperationError, categories } from "./shared";
import { conflicts, timetable, type ResearchReview, type Snapshot, type Course } from "./model";
import { CatalogFilters, emptyFilters } from "./CatalogFilters";
import {
  catalogGroups,
  catalogMarks,
  courseResearchReviews,
  hasCatalogResearchReviews,
  markColors,
} from "./catalog-view";
import { sameCourse, saturated } from "./course-groups";
import { CourseDetails } from "./CourseDetails";
import { EnrollmentChoice, type EnrollmentChoiceInput } from "./EnrollmentChoice";
import { useVolunteerPlan, VolunteerPlan } from "./VolunteerPlan";
import { aggregateCourses, buildTree } from "./academic/tree";
import CourseActionDialog from "./CourseActionDialog";

const reviewSourceKind: Record<ResearchReview["sources"][number]["kind"], string> = {
  official: "学校资料",
  student_report: "学生反馈",
  other: "其他资料",
};

function safeResearchUrl(value: string) {
  try {
    const url = new URL(value);
    return value.trim() === value &&
      ![...value].some(
        (character) => character.charCodeAt(0) < 32 || character.charCodeAt(0) === 127,
      ) &&
      ["http:", "https:"].includes(url.protocol) &&
      !!url.hostname &&
      !url.username &&
      !url.password
      ? url.href
      : undefined;
  } catch {
    return undefined;
  }
}

function AiHintCard({
  children,
  className,
  color,
}: {
  children: ReactNode;
  className?: string;
  color?: keyof typeof markColors | null;
}) {
  return (
    <Card variant="filled" role="group" aria-label="AI 提示" className={className}>
      <div className="grid min-w-0 gap-2 text-sm [overflow-wrap:anywhere]">
        <strong
          className={
            color ? `w-fit rounded-inner border px-2 py-0.5 ${markColors[color]}` : "text-primary"
          }
        >
          AI 提示
        </strong>
        {children}
      </div>
    </Card>
  );
}

function ResearchReviewBlock({ title, review }: { title: string; review: ResearchReview }) {
  const sources = review.sources.flatMap((source) => {
    const url = safeResearchUrl(source.url);
    return url ? [{ ...source, url }] : [];
  });
  return (
    <section className="grid gap-1 text-xs">
      <strong>{title}</strong>
      <p className="whitespace-pre-wrap [overflow-wrap:anywhere]">{review.summary}</p>
      {review.insufficientEvidence && <p className="text-warning">资料有限，结论尚待核实。</p>}
      {sources.length > 0 && (
        <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
          {sources.map((source, index) => (
            <Button
              key={`${source.url}-${source.title}-${index}`}
              size="xs"
              variant="text"
              aria-label={`打开来源：${source.title}`}
              onClick={() =>
                void openPublicUrl(source.url).catch(() =>
                  toast.danger("无法打开系统浏览器，请稍后重试。"),
                )
              }
            >
              <LuExternalLink aria-hidden="true" />
              {source.title} · {reviewSourceKind[source.kind]}
            </Button>
          ))}
        </div>
      )}
    </section>
  );
}

export default function CatalogPage() {
  const cacheOnly = useCacheMode();
  const { snapshot: s, run, pending, errors } = useEnrollment(cacheOnly);
  const [cached, setCached] = useState<{
    courses: Course[];
    context: Snapshot["context"];
    total: number;
    complete: boolean;
    updatedAt: number | null;
    cachedPages: number;
    query: { category: string; keyword: string; page: number };
  }>();
  const shown = cacheOnly
    ? cached?.context.student === s?.context.student &&
      cached?.context.batch === s?.context.batch &&
      cached?.context.term === s?.context.term &&
      cached?.context.campus === s?.context.campus
      ? cached
      : undefined
    : s;
  const search = useSearch({ from: "/study/enrollment/" });
  const [keyword, setKeyword] = useState(search.keyword ?? s?.query.keyword ?? "");
  const [category, setCategory] = useState(
    search.category === undefined
      ? s?.query.category === "TJKC"
        ? "FANKC"
        : (s?.query.category ?? "FANKC")
      : categories[search.category]
        ? search.category
        : "",
  );
  const [filters, setFilters] = useState(emptyFilters);
  const fullCache = ["TJKC", "FANKC", "TYKC"].includes(category);
  const { teacher, time, free, available, laterRank, hideSaturated } = filters;
  const [external, setExternal] = useState({ scope: "", sort: false, notes: true });
  const activeScope = s?.catalogPrefs?.scope ?? "";
  const display =
    external.scope === activeScope ? external : { scope: activeScope, sort: false, notes: true };
  const [preview, setPreview] = useState<{ scope: string; id: string }>();
  const scope = JSON.stringify([s?.context, s?.stage, category, shown?.query]);
  const trialId = preview?.scope === scope ? preview.id : undefined;
  const setTrial = (id?: string) => setPreview(id ? { scope, id } : undefined);
  const [selection, setSelection] = useState<EnrollmentChoiceInput>();
  const [details, setDetails] = useState<{ type: "plan" | "conflict"; courses: Course[] }>();
  const [assistant, setAssistant] = useState<EnrollmentChoiceInput>();
  const plan = useVolunteerPlan(s);
  const pre = s?.stage === "preselect";
  const needsCategorySelection = search.category !== undefined && !categories[category];
  const loadedQuery = cacheOnly ? cached?.query : s?.query;
  const comparisonResultsPending =
    !fullCache &&
    search.category !== undefined &&
    !needsCategorySelection &&
    (!loadedQuery || loadedQuery.category !== category || loadedQuery.keyword !== keyword);
  useEffect(() => {
    setFilters(emptyFilters);
    setSelection(undefined);
    setAssistant(undefined);
    setDetails(undefined);
  }, [s?.context.student, s?.context.batch, s?.context.campus, s?.stage]);
  const live = !cacheOnly && canSelect(s) && !s?.closed;
  const refreshing = !!(pending.refresh || (!cacheOnly && s?.refreshing));
  const initial = useRef("");
  const formAccount = useRef("");
  const refresh = (page = 0, directory = category) => {
    if (!categories[directory]) return;
    const query = { category: directory, keyword, page };
    if (cacheOnly)
      void run<NonNullable<typeof cached>>({ type: "cache", query }).then((v) => v && setCached(v));
    else void run({ type: "refresh", query });
  };
  useEffect(() => {
    if (!s) return;
    const query = { category, keyword, page: 0 };
    if (formAccount.current !== s.context.student) {
      formAccount.current = s.context.student;
      query.category =
        search.category === undefined
          ? s.query.category === "TJKC"
            ? "FANKC"
            : s.query.category
          : categories[search.category]
            ? search.category
            : "";
      query.keyword = search.keyword ?? s.query.keyword;
      setCategory(query.category);
      setKeyword(query.keyword);
    }
    if (search.category !== undefined) {
      query.category = categories[search.category] ? search.category : "";
      query.keyword = search.keyword ?? keyword;
      setCategory(query.category);
      setKeyword(query.keyword);
    }
    const key = `${cacheOnly}:${s.context.student}:${s.context.batch}:${s.context.campus}:${query.category}:${query.keyword}`;
    if (!categories[query.category]) return;
    if ((cacheOnly || canSelect(s)) && initial.current !== key) {
      initial.current = key;
      if (cacheOnly)
        void run<NonNullable<typeof cached>>({ type: "cache", query }).then(
          (v) => v && setCached(v),
        );
      else void run({ type: "refresh", query });
    }
  }, [
    s?.context.student,
    s?.context.batch,
    s?.context.campus,
    s?.loggedIn,
    s?.admission,
    search.category,
    search.keyword,
    cacheOnly,
  ]);
  const academicIndex = useMemo(
    () =>
      new Map(
        s?.academic
          ? aggregateCourses(buildTree(s.academic), "plan").map((c) => [c.code, c] as const)
          : [],
      ),
    [s?.academic?.updatedAt, s?.context.student],
  );
  const scheduled = pre
    ? [...(s?.selected.filter((y) => y.rank == null) ?? []), ...plan.choices]
    : (s?.selected ?? []);
  const busy = timetable(scheduled, []).slots;
  const hasConflict = (x: Course) =>
    x.conflict ||
    timetable([x], []).slots.some((a) =>
      busy.some((b) => !sameCourse(x, b.course) && conflicts(a, b)),
    );
  const keep = (x: Course) =>
    scheduled.some((y) => x.id === y.id) ||
    s?.selected.some((y) => y.id === x.id) ||
    selection?.course.id === x.id;
  const allRows = needsCategorySelection || comparisonResultsPending ? [] : (shown?.courses ?? []);
  const filteredRows = fullCache
    ? allRows.filter(
        (c) =>
          !keyword.trim() ||
          [c.name, c.code, c.teacher].some((v) =>
            v.toLowerCase().includes(keyword.trim().toLowerCase()),
          ),
      )
    : allRows;
  const rows = filteredRows;
  const nature = (c: Course) =>
    c.nature?.trim() ||
    academicIndex
      .get(c.code)
      ?.records.map((row) => String(row.KCXZDM_DISPLAY ?? "").trim())
      .find(Boolean) ||
    "";
  const required = (c: Course) => nature(c).endsWith("必修") || nature(c) === "必修课";
  const recommended = (c: Course) => c.recommended || loadedQuery?.category === "TJKC";
  const marks = catalogMarks(s, rows);
  const courses = rows.filter(
    (c) =>
      c.teacher.includes(teacher.trim()) &&
      c.schedule.replaceAll("星期", "周").includes(time.trim().replaceAll("星期", "周")) &&
      (!filters.onlyRequired || required(c)) &&
      (!filters.onlyRecommended || recommended(c)) &&
      (keep(c) ||
        ((!free || !hasConflict(c)) &&
          (!available || pre || c.remaining == null || c.remaining > 0))),
  );
  const hasReviews = hasCatalogResearchReviews(s, courses);
  const groups = catalogGroups(
    courses,
    s,
    required,
    filters.requiredFirst,
    display.sort ? marks : undefined,
  );
  const alternatives = groups.find((g) => g.classes.some((c) => c.id === trialId))?.classes ?? [];
  const trial = alternatives.find((c) => c.id === trialId);
  return (
    <div className="grid gap-4">
      <Card variant="outlined">
        <div className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-2 pb-3 md:grid-cols-[180px_minmax(0,1fr)_auto]">
          <div className="col-span-2 grid min-w-0 md:col-auto">
            <Choice
              label="课程目录"
              value={category}
              onChange={(v) => {
                setCategory(v);
                refresh(0, v);
              }}
              items={Object.entries(categories).map(([id, label]) => ({ id, label }))}
            />
          </div>
          <TextField
            label="搜索课程"
            value={keyword}
            {...bindField(setKeyword)}
            onKeyDown={(e: React.ChangeEvent<HTMLTextAreaElement> | any) =>
              e.key === "Enter" && refresh()
            }
            placeholder="课程名、课程号或教师"
          />
          <Button
            className="self-center"
            disabled={!!(pending.refresh || pending.cache) || !categories[category]}
            onClick={() => refresh()}
          >
            <LuSearch />
            {cacheOnly ? "检索缓存" : "查找课程"}
          </Button>
          {needsCategorySelection && (
            <p role="status" className="col-span-2 text-sm text-muted md:col-span-3">
              已选课程类别未知。请选择课程目录后查找可换教学班。
            </p>
          )}
        </div>
        <CatalogFilters
          value={filters}
          change={setFilters}
          pre={pre}
          hasMarks={marks.size > 0}
          hasHints={marks.size > 0 || hasReviews}
          sort={display.sort}
          notes={display.notes}
          onSort={() => setExternal({ ...display, sort: !display.sort })}
          onNotes={() => setExternal({ ...display, notes: !display.notes })}
        />
      </Card>
      {trial &&
        s &&
        createPortal(
          <Dialog open headline="试排课表" onClose={() => setTrial(undefined)}>
            <div className="max-h-[68vh] grid gap-3 w-[min(75vw,30rem)] max-w-full overflow-y-auto p-1">
              {alternatives.length > 1 && (
                <Choice
                  label="比较教学班"
                  value={trial.id}
                  onChange={setTrial}
                  items={alternatives.map((c) => ({
                    id: c.id,
                    label: [c.section || c.id, c.teacher, hasConflict(c) ? "有冲突" : ""]
                      .filter(Boolean)
                      .join(" · "),
                  }))}
                />
              )}
              <Schedule state={s} trial={trial} />
            </div>
            <Button slot="actions" onClick={() => setTrial(undefined)}>
              返回选课
            </Button>
          </Dialog>,
          document.body,
        )}
      <OperationError
        message={
          errors.refresh ||
          (!cacheOnly && s?.refreshError) ||
          errors.cache ||
          errors.cacheSnapshot ||
          errors.muteGroup ||
          errors.pin
        }
        onRetry={() => refresh(shown?.query.page ?? 0)}
      />
      <div className="flex flex-wrap items-center justify-between gap-2 text-sm text-muted">
        <span>
          {fullCache ? "本地全量缓存" : "当前页"} · {groups.length} 门课 · {courses.length} 个教学班
          <span className="block text-xs md:ml-2 md:inline">
            {shown?.updatedAt
              ? `缓存更新于 ${new Date(shown.updatedAt).toLocaleString()}`
              : "尚未加载课程"}
          </span>
        </span>
        <Button
          size="xs"
          variant="text"
          disabled={refreshing}
          onClick={() => refresh(shown?.query.page ?? 0)}
        >
          <LuRefreshCw className={refreshing ? "animate-spin" : undefined} />
          {cacheOnly ? "重新读取缓存" : refreshing ? "刷新中" : "刷新"}
        </Button>
      </div>
      {fullCache && <p className="text-xs text-muted">本目录已全量缓存，搜索和翻页在本地完成。</p>}
      {cacheOnly && (
        <p className="text-xs text-muted">
          已缓存 {shown && "total" in shown ? shown.total : 0}{" "}
          个匹配教学班；仅检索已缓存内容，未缓存页面不会自动联网补齐。
        </p>
      )}
      <div className="grid gap-3" data-testid="catalog-courses">
        {groups.map(({ classes: group, muted, required: isRequired }) => {
          const c = group[0];
          const codes = [...new Set(group.map((x) => x.code).filter(Boolean))];
          const groupReviews = codes.flatMap((code) => {
            const course = group.find((x) => x.code === code);
            const review = course && courseResearchReviews(s, course).groupReview;
            return review ? [{ code, review }] : [];
          });
          const classReviewCount = group.filter(
            (course) => !!courseResearchReviews(s, course).classReview,
          ).length;
          const matches = codes.flatMap((code) => academicIndex.get(code) ?? []);
          const statuses = [...new Set(matches.flatMap((a) => a.statuses))];
          const hasSelected = group.some(
            (x) =>
              s?.selected.some((y) => sameCourse(x, y)) ||
              plan.choices.some((y) => sameCourse(x, y)),
          );
          const classes = group.filter(
            (x) =>
              !pre ||
              !laterRank ||
              !hideSaturated ||
              !saturated(x) ||
              x.id === selection?.course.id ||
              s?.selected.some((y) => y.id === x.id) ||
              plan.choices.some((y) => y.id === x.id),
          );
          return (
            <Card
              key={group
                .map((x) => x.id)
                .sort()
                .join("|")}
              variant="outlined"
            >
              <div className="flex flex-wrap items-center gap-2 text-xs">
                {muted && <strong className="text-muted">已屏蔽</strong>}
                {isRequired && <strong className="text-primary">必修</strong>}
                {!isRequired && nature(c) && <span>{nature(c)}</span>}
                {group.some(recommended) && <span className="text-primary">含本班推荐</span>}
                <Button
                  className="ml-auto"
                  size="xs"
                  variant="text"
                  disabled={
                    cacheOnly ||
                    !!pending.muteGroup ||
                    !!(s?.manualBatch && (s.closed || s.admission !== "ready"))
                  }
                  onClick={() =>
                    void run({ type: "muteGroup", id: c.id, context: s?.context, muted: !muted })
                  }
                >
                  {muted ? "解除屏蔽" : "屏蔽课程"}
                </Button>
              </div>
              <details open={!muted && !hasSelected} className="pt-1">
                <summary className="cursor-pointer">
                  <span className="font-semibold">{c.name}</span>
                  <span className="ml-2 inline-flex flex-wrap gap-2 text-sm text-muted">
                    {codes.join(" / ")} · {c.credits ?? "未知"} 学分 ·{" "}
                    {categories[c.category] ?? c.category}
                    {statuses.length > 0 && ` · ${statuses.join(" / ")}`}
                    {matches
                      .filter((m) => m.conflict)
                      .map((m) => (
                        <span key={m.id}>
                          <span>学业记录有差异</span> · <span>{m.credits.join("、")} 学分</span>
                        </span>
                      ))}
                    {" · "}
                    {classes.length}/{group.length} 班
                    {groupReviews.length > 0 && (
                      <span className="text-primary">
                        AI 课程评价 · {groupReviews.map(({ code }) => code).join(" / ")}
                      </span>
                    )}
                    {classReviewCount > 0 && (
                      <span className="text-primary">AI 教学班评价 · {classReviewCount} 班</span>
                    )}
                  </span>
                </summary>
                <div className="mt-2 grid gap-2">
                  <Button
                    size="xs"
                    variant="text"
                    onClick={() => setDetails({ type: "plan", courses: group })}
                  >
                    培养方案
                  </Button>
                  {display.notes && groupReviews.length > 0 && (
                    <AiHintCard>
                      {groupReviews.map(({ code, review }) => (
                        <ResearchReviewBlock
                          key={code}
                          title={`AI 课程评价 · ${code}`}
                          review={review}
                        />
                      ))}
                    </AiHintCard>
                  )}
                </div>
                {!classes.length && (
                  <p className="px-2 py-3 text-muted">本组教学班的一志愿人数均已满。</p>
                )}
                <div className="hidden items-center gap-3 border-b border-separator p-2 text-xs text-muted md:grid md:grid-cols-[minmax(6rem,1fr)_minmax(9rem,2fr)_minmax(6rem,1fr)_minmax(6rem,1fr)]">
                  <span>班级 / 教师</span>
                  <span>时间、地点与备注</span>
                  <span>{pre ? "一志愿 / 容量" : "余量 / 容量"}</span>
                  <span>我的选课</span>
                </div>
                {classes.map((x) => {
                  const rank = plan.choices.find((y) => y.id === x.id)?.rank;
                  const selected = s?.selected.find(
                    (y) => sameCourse(x, y) && (!pre || y.rank == null),
                  );
                  const school = s?.selected.find((y) => y.id === x.id);
                  const dim = pre && laterRank && saturated(x) && (!rank || rank > 1);
                  const clash = hasConflict(x);
                  const mark = marks.get(x.id);
                  const note = mark?.note;
                  const color = mark?.color;
                  const { classReview } = courseResearchReviews(s, x);
                  return (
                    <div
                      key={x.id}
                      className="grid grid-cols-[1fr_auto] items-start gap-2 border-b border-separator p-2 last:border-b-0 md:grid-cols-[minmax(6rem,1fr)_minmax(9rem,2fr)_minmax(6rem,1fr)_minmax(6rem,1fr)] md:gap-3"
                    >
                      <div className={dim ? "opacity-60" : undefined}>
                        <p className="font-medium">{x.teacher || "教师待定"}</p>
                        {recommended(x) && (
                          <p className="text-xs font-medium text-primary">本班推荐</p>
                        )}
                        {display.sort && mark && (
                          <p className="text-xs text-muted">AI 排序 #{mark.position}</p>
                        )}
                        <p className="text-xs text-muted">
                          {x.section || x.id}
                          {x.isMooc && " · MOOC"}
                        </p>
                      </div>
                      <div
                        className={`order-3 col-span-2 text-sm md:order-none md:col-auto ${dim ? "opacity-60" : ""}`}
                      >
                        <p>{x.schedule || "时间地点待定"}</p>
                        <CourseCampusWarning course={x} studentCampus={s?.studentCampus} />
                        {x.note && <p className="text-sm text-muted">{x.note}</p>}
                        {x.hasTest && <p className="text-xs text-muted">关联实验班</p>}
                        {clash && (
                          <Button
                            size="xs"
                            variant="text"
                            onClick={() => setDetails({ type: "conflict", courses: [x] })}
                          >
                            查看时间冲突
                          </Button>
                        )}
                      </div>
                      <div className="text-sm tabular-nums">
                        <p>
                          <span className="md:hidden">{pre ? "一志愿" : "剩余"} </span>
                          {(pre ? x.firstCount : x.remaining) ?? "未知"} / {x.capacity ?? "未知"}
                        </p>
                        {pre && saturated(x) && <p className="text-xs text-muted">一志愿满容</p>}
                      </div>
                      <div className="order-4 col-span-2 flex flex-wrap gap-1 md:order-none md:col-auto">
                        {rank && (
                          <span className="basis-full text-xs">
                            第 {rank} 志愿 · {school?.rank === rank ? "已报" : "待应用"}
                          </span>
                        )}
                        {school && selected?.id !== x.id && !rank && (
                          <span className="basis-full text-xs">待撤回</span>
                        )}
                        {selected?.id === x.id ? (
                          <span className="text-sm">已选</span>
                        ) : (
                          <Button
                            size="xs"
                            variant="tonal"
                            disabled={
                              !live ||
                              plan.busy ||
                              !!s?.plan?.pending ||
                              (!pre && s?.stage !== "direct") ||
                              (pre && !!selected)
                            }
                            onClick={() =>
                              setSelection({ course: x, old: pre ? undefined : selected })
                            }
                          >
                            {pre ? (rank ? "调整" : "选择志愿") : selected ? "换班" : "选课"}
                          </Button>
                        )}
                        {!pre && live && s?.stage === "direct" && selected?.id !== x.id && (
                          <Button
                            size="xs"
                            variant="text"
                            onClick={() => setAssistant({ course: x, old: selected })}
                          >
                            {selected ? "自动换班" : "加入队列"}
                          </Button>
                        )}
                        <Button
                          size="xs"
                          variant="text"
                          aria-label={`试排 ${x.name} ${x.teacher}`}
                          onClick={() => setTrial(x.id)}
                        >
                          试排
                        </Button>
                        <Button
                          disabled={cacheOnly}
                          size="xs"
                          variant={s?.pins.includes(x.id) ? "tonal" : "text"}
                          aria-label={`${s?.pins.includes(x.id) ? "取消" : ""}置顶 ${x.name}`}
                          onClick={() =>
                            void run({ type: "pin", id: x.id, pinned: !s?.pins.includes(x.id) })
                          }
                        >
                          <LuPin />
                        </Button>
                      </div>
                      {display.notes && (note || color || classReview) && (
                        <AiHintCard className="order-last col-span-full" color={color}>
                          {note && <p className="whitespace-pre-wrap">{note}</p>}
                          {classReview && (
                            <ResearchReviewBlock
                              title={`AI 教学班评价 · ${x.code}`}
                              review={classReview}
                            />
                          )}
                        </AiHintCard>
                      )}
                    </div>
                  );
                })}
              </details>
            </Card>
          );
        })}
      </div>
      {!courses.length && !needsCategorySelection && !comparisonResultsPending && (
        <Card variant="outlined">
          <div className="p-4">
            <EmptyState
              icon={<LuSearch className="size-10" aria-hidden="true" />}
              title={cacheOnly ? "未找到缓存课程" : "暂无匹配课程"}
              description={
                cacheOnly
                  ? "未缓存匹配课程；这不代表学校当前没有相关课程。"
                  : "调整目录和关键词后查询；连接不可用时仍可查看已有缓存。"
              }
              action={
                <Button size="xs" variant="tonal" onClick={() => refresh()}>
                  <LuRefreshCw />
                  重新查询
                </Button>
              }
            />
          </div>
        </Card>
      )}
      {!fullCache && (
        <div className="flex items-center justify-center gap-4">
          <Button
            variant="tonal"
            disabled={!!(pending.refresh || pending.cache) || !shown?.query.page}
            onClick={() => refresh((shown?.query.page ?? 1) - 1)}
          >
            上一页
          </Button>
          <span className="text-sm">第 {(shown?.query.page ?? 0) + 1} 页</span>
          <Button
            variant="tonal"
            disabled={!!(pending.refresh || pending.cache) || shown?.complete}
            onClick={() => refresh((shown?.query.page ?? 0) + 1)}
          >
            下一页
          </Button>
        </div>
      )}
      {!cacheOnly && (
        <>
          <VolunteerPlan
            state={s}
            plan={plan}
            onEdit={(course, drop) => setSelection({ course, drop })}
          />
          {selection && (
            <EnrollmentChoice
              key={selection.course.id}
              selection={selection}
              onClose={() => setSelection(undefined)}
              onSave={plan.save}
            />
          )}
          {assistant && (
            <CourseActionDialog selection={assistant} onClose={() => setAssistant(undefined)} />
          )}
        </>
      )}
      {details && (
        <CourseDetails
          detail={details}
          academic={s?.academic}
          scheduled={scheduled.filter((c) => !sameCourse(c, details.courses[0]))}
          studentCampus={s?.studentCampus}
          close={() => setDetails(undefined)}
        />
      )}
    </div>
  );
}
