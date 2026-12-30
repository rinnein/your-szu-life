import { useEffect, useMemo, useRef, useState } from "react";
import { useSearch } from "@tanstack/react-router";
import { createPortal } from "react-dom";
import { Schedule } from "./TimetablePage";
import { Dialog, Card, TextField, Button } from "material/react";
import { bindField } from "../ui";
import { LuPin, LuSearch, LuRefreshCw } from "react-icons/lu";
import { EmptyState } from "../components";
import { useCacheMode, canSelect } from "./view-mode";
import { useEnrollment } from "./use-enrollment";
import { Choice, OperationError, categories } from "./shared";
import { conflicts, timetable, type Course } from "./model";
import { courseGroups, sameCourse, saturated } from "./course-groups";
import { CourseDetails } from "./CourseDetails";
import { EnrollmentChoice, type EnrollmentChoiceInput } from "./EnrollmentChoice";
import { useVolunteerPlan, VolunteerPlan } from "./VolunteerPlan";
import { aggregateCourses, buildTree } from "./academic/tree";
import CourseActionDialog from "./CourseActionDialog";
export default function CatalogPage() {
  const cacheOnly = useCacheMode();
  const { snapshot: s, run, pending, errors } = useEnrollment(cacheOnly);
  const [cached, setCached] = useState<{
    courses: Course[];
    context: { student: string };
    total: number;
    complete: boolean;
    updatedAt: number | null;
    cachedPages: number;
    query: { category: string; keyword: string; page: number };
  }>();
  const shown = cacheOnly
    ? cached?.context.student === s?.context.student
      ? cached
      : undefined
    : s;
  const search = useSearch({ from: "/study/enrollment/" });
  const [keyword, setKeyword] = useState(search.keyword ?? s?.query.keyword ?? "");
  const [category, setCategory] = useState(
    search.category === undefined
      ? (s?.query.category ?? "TJKC")
      : categories[search.category]
        ? search.category
        : "",
  );
  const [moreFilters, setMoreFilters] = useState(false);
  const [preview, setPreview] = useState<{ scope: string; id: string }>();
  const scope = JSON.stringify([s?.context, s?.stage, category, shown?.query]);
  const trialId = preview?.scope === scope ? preview.id : undefined;
  const setTrial = (id?: string) => setPreview(id ? { scope, id } : undefined);
  const [free, setFree] = useState(false);
  const [available, setAvailable] = useState(false);
  const [teacher, setTeacher] = useState("");
  const [time, setTime] = useState("");
  const [selection, setSelection] = useState<EnrollmentChoiceInput>();
  const [details, setDetails] = useState<{ type: "plan" | "conflict"; courses: Course[] }>();
  const [laterRank, setLaterRank] = useState(false);
  const [hideSaturated, setHideSaturated] = useState(false);
  const [assistant, setAssistant] = useState<EnrollmentChoiceInput>();
  const plan = useVolunteerPlan(s);
  const pre = s?.stage === "preselect";
  const needsCategorySelection = search.category !== undefined && !categories[category];
  const loadedQuery = cacheOnly ? cached?.query : s?.query;
  const comparisonResultsPending =
    search.category !== undefined &&
    !needsCategorySelection &&
    (!loadedQuery || loadedQuery.category !== category || loadedQuery.keyword !== keyword);
  useEffect(() => {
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
  const resetFilters = () => {
    setTeacher("");
    setTime("");
    refresh();
  };
  useEffect(() => {
    if (!s) return;
    const query = { category, keyword, page: 0 };
    if (formAccount.current !== s.context.student) {
      formAccount.current = s.context.student;
      query.category =
        search.category === undefined
          ? s.query.category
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
  const courses = [
    ...(needsCategorySelection || comparisonResultsPending ? [] : (shown?.courses ?? [])),
  ]
    .filter(
      (c) =>
        c.teacher.includes(teacher) &&
        c.schedule.includes(time) &&
        (keep(c) ||
          ((!free || !hasConflict(c)) &&
            (!available || pre || c.remaining == null || c.remaining > 0))),
    )
    .sort((a, b) => Number(s?.pins.includes(b.id)) - Number(s?.pins.includes(a.id)));
  const groups = courseGroups(courses);
  const alternatives = groups.find((group) => group.some((c) => c.id === trialId)) ?? [];
  const trial = alternatives.find((c) => c.id === trialId);
  return (
    <div className="grid gap-4">
      <Card variant="outlined">
        <div className="grid gap-3 md:grid-cols-[180px_minmax(0,1fr)_auto] p-4">
          <Choice
            label="课程目录"
            value={category}
            onChange={(v) => {
              setCategory(v);
              refresh(0, v);
            }}
            items={Object.entries(categories).map(([id, label]) => ({ id, label }))}
          />
          <TextField
            label="搜索课程"
            value={keyword}
            {...bindField(setKeyword)}
            onKeyDown={(e: React.ChangeEvent<HTMLTextAreaElement> | any) =>
              e.key === "Enter" && refresh()
            }
            placeholder="课程名称或课程代码"
          />
          <Button
            className="self-end"
            disabled={!!(pending.refresh || pending.cache) || !categories[category]}
            onClick={resetFilters}
          >
            <LuSearch />
            {cacheOnly ? "检索缓存" : "查找课程"}
          </Button>
          {needsCategorySelection && (
            <p role="status" className="text-sm text-muted md:col-span-3">
              已选课程类别未知。请选择课程目录后查找可换教学班。
            </p>
          )}
          <Button
            className="md:hidden"
            variant="text"
            aria-expanded={moreFilters}
            onClick={() => setMoreFilters((v) => !v)}
          >
            {moreFilters ? "收起筛选" : "更多筛选"}
          </Button>
          <div className={moreFilters ? "contents" : "hidden md:contents"}>
            <TextField
              label="本页教师"
              value={teacher}
              {...bindField(setTeacher)}
              placeholder="不限教师"
            />
            <TextField
              label="本页上课时间"
              value={time}
              {...bindField(setTime)}
              placeholder="例如 星期一"
            />
          </div>
        </div>
      </Card>
      <div className="flex flex-wrap gap-2">
        <Button
          size="xs"
          variant={free ? "filled" : "tonal"}
          aria-pressed={free}
          onClick={() => setFree(!free)}
        >
          隐藏冲突
        </Button>
        {!pre && (
          <Button
            size="xs"
            variant={available ? "filled" : "tonal"}
            aria-pressed={available}
            onClick={() => setAvailable(!available)}
          >
            隐藏已满
          </Button>
        )}
        {(free || available || time || teacher) && (
          <Button
            size="xs"
            variant="text"
            onClick={() => {
              setFree(false);
              setAvailable(false);
              setTeacher("");
              setTime("");
            }}
          >
            清除筛选
          </Button>
        )}
      </div>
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
          errors.pin
        }
        onRetry={() => refresh(shown?.query.page ?? 0)}
      />
      <div className="flex flex-wrap items-center justify-between gap-2 text-sm text-muted">
        <span>
          本页 {groups.length} 门课 · {courses.length} 个教学班 ·{" "}
          {shown?.updatedAt
            ? `缓存更新于 ${new Date(shown.updatedAt).toLocaleString()}`
            : "尚未加载课程"}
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
      {cacheOnly && (
        <p className="text-xs text-muted">
          已缓存 {cached?.total ?? 0} 个匹配教学班；仅检索已缓存内容，未缓存页面不会自动联网补齐。
        </p>
      )}
      {pre && (
        <div className="flex flex-wrap gap-2">
          <Button
            size="xs"
            variant={laterRank ? "tonal" : "text"}
            aria-pressed={laterRank}
            onClick={() => setLaterRank((v) => !v)}
          >
            比较第二及以后志愿
          </Button>
          {laterRank && (
            <Button
              size="xs"
              variant="text"
              aria-pressed={hideSaturated}
              onClick={() => setHideSaturated((v) => !v)}
            >
              {hideSaturated ? "显示满一志愿班" : "隐藏满一志愿班"}
            </Button>
          )}
        </div>
      )}
      <div className="grid gap-3" data-testid="catalog-courses">
        {groups.map((group) => {
          const c = group[0];
          const codes = [...new Set(group.map((x) => x.code).filter(Boolean))];
          const matches = codes.flatMap((code) => academicIndex.get(code) ?? []);
          const statuses = [...new Set(matches.flatMap((a) => a.statuses))];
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
            <Card key={c.id} variant="outlined">
              <details open className="p-4">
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
                  </span>
                </summary>
                <div className="mt-2">
                  <Button
                    size="xs"
                    variant="text"
                    onClick={() => setDetails({ type: "plan", courses: group })}
                  >
                    培养方案
                  </Button>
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
                  return (
                    <div
                      key={x.id}
                      className="grid grid-cols-[1fr_auto] items-start gap-2 border-b border-separator p-2 last:border-b-0 md:grid-cols-[minmax(6rem,1fr)_minmax(9rem,2fr)_minmax(6rem,1fr)_minmax(6rem,1fr)] md:gap-3"
                    >
                      <div className={dim ? "opacity-60" : undefined}>
                        <p className="font-medium">{x.teacher || "教师待定"}</p>
                        <p className="text-xs text-muted">
                          {x.section || x.id}
                          {x.isMooc && " · MOOC"}
                        </p>
                      </div>
                      <div
                        className={`order-3 col-span-2 text-sm md:order-none md:col-auto ${dim ? "opacity-60" : ""}`}
                      >
                        <p>{x.schedule || "时间地点待定"}</p>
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
          close={() => setDetails(undefined)}
        />
      )}
    </div>
  );
}
