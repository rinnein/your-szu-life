import { useState } from "react";
import { Button, Card, Dialog } from "material/react";
import { createPortal } from "react-dom";
import { useEnrollment } from "./use-enrollment";
import type { Course, Snapshot } from "./model";
import { sameVolunteer } from "./course-groups";
import { OperationError } from "./shared";

export const volunteerChoices = (s?: Snapshot) =>
  s?.plan?.draft?.choices ?? s?.selected.filter((c) => c.rank != null) ?? [];

export function useVolunteerPlan(s?: Snapshot) {
  const { run, pending, errors } = useEnrollment();
  const [history, setHistory] = useState<{ scope: string; choices: Course[]; reserve: Course[] }[]>(
    [],
  );
  const scope = JSON.stringify(s?.context);
  const choices = volunteerChoices(s);
  const reserve = s?.plan?.reserve ?? [];
  const save = async (next: Course[], overflow: Course[]) => {
    const result = await run({
      type: "saveDraft",
      context: s?.context,
      choices: next,
      reserve: overflow,
    });
    if (result) setHistory((states) => [...states, { scope, choices, reserve }]);
    return result;
  };
  const last = history[history.length - 1];
  const undo = async () => {
    if (!last || last.scope !== scope) return;
    if (
      await run({
        type: "saveDraft",
        context: s?.context,
        choices: last.choices,
        reserve: last.reserve,
      })
    )
      setHistory((states) => states.slice(0, -1));
  };
  const discard = async () => {
    if (await run({ type: "discardDraft", context: s?.context })) setHistory([]);
  };
  const apply = async () => {
    if (await run({ type: "applyDraft", context: s?.context })) setHistory([]);
  };
  return {
    choices,
    reserve,
    save,
    undo,
    discard,
    apply,
    canUndo: last?.scope === scope,
    busy: !!(pending.saveDraft || pending.applyDraft || pending.discardDraft),
    error: errors.saveDraft || errors.applyDraft || errors.discardDraft,
  };
}

export function VolunteerPlan({
  state,
  plan,
  onEdit,
}: {
  state?: Snapshot;
  plan: ReturnType<typeof useVolunteerPlan>;
  onEdit: (course: Course, drop?: boolean) => void;
}) {
  const [showApply, setShowApply] = useState(false);
  if (state?.stage !== "preselect") return null;
  const draft = state.plan?.draft;
  const pending = state.plan?.pending;
  const removed =
    draft?.baseline.filter((c) => !draft.choices.some((d) => sameVolunteer(c, d))) ?? [];
  const added =
    draft?.choices.filter((c) => !draft.baseline.some((d) => sameVolunteer(c, d))) ?? [];
  const actual = state.selected.filter((c) => c.rank);
  const externalChange =
    draft &&
    (actual.length !== draft.baseline.length ||
      actual.some((c) => !draft.baseline.some((d) => sameVolunteer(c, d))));
  const writes = [...removed, ...added];
  const byClass = new Map<string, { course: Course; count: number }>();
  for (const course of writes) {
    byClass.set(course.id, { course, count: (byClass.get(course.id)?.count ?? 0) + 1 });
  }
  const today = new Intl.DateTimeFormat("sv-SE", { timeZone: "Asia/Shanghai" }).format(new Date());
  const used = state.plan?.day === today ? state.plan.operations : {};
  const remaining = (id: string) => 3 - (used?.[id] ?? 0);
  const overQuota = [...byClass.values()].some(({ course, count }) => remaining(course.id) < count);
  const locked = !!(state.closed || pending || plan.busy);
  const readOnlyManualBatch = !!state.manualBatch && (state.closed || state.admission !== "ready");
  const display = [
    ...plan.choices,
    ...removed.filter((c) => !plan.choices.some((d) => c.id === d.id)),
  ];
  return (
    <>
      <OperationError
        message={plan.error || (externalChange ? "学校志愿已变化，请核对差异后放弃旧草稿。" : "")}
      />
      {pending && (
        <p role="status">
          正在核验 {pending.course.name} 的{pending.drop ? "撤回" : "报名"}结果。可刷新学校记录。
        </p>
      )}
      {(display.length > 0 || plan.reserve.length > 0) && (
        <Card variant="outlined">
          <div className="grid gap-3 p-4">
            <h3 className="font-semibold">我的志愿</h3>
            {[...display]
              .sort((a, b) => (a.rank ?? 0) - (b.rank ?? 0))
              .map((course) => {
                const dropping = !plan.choices.some((c) => c.id === course.id);
                const previous = removed.find((old) => old.id === course.id);
                const labSummary =
                  previous && !sameVolunteer({ ...previous, rank: course.rank }, course)
                    ? `实验班 ${previous.testIds.join("、") || "未选择"} → ${course.testIds.join("、") || "未选择"}`
                    : `实验班 ${course.testIds.join("、") || "未选择"}`;
                const status = dropping
                  ? "待撤回"
                  : added.some((c) => sameVolunteer(course, c))
                    ? removed.some((c) => c.id === course.id)
                      ? "待调序"
                      : "待新增"
                    : "学校已报";
                return (
                  <div
                    key={course.id}
                    className="flex flex-wrap items-center gap-2 border-b border-separator pb-2"
                  >
                    <span className="min-w-0 flex-1">
                      第 {course.rank} 志愿 · {course.name} · {course.teacher} · {status}
                      {course.hasTest && (
                        <span className="block text-sm text-muted">{labSummary}</span>
                      )}
                    </span>
                    <Button
                      size="xs"
                      variant="text"
                      disabled={locked}
                      onClick={() => onEdit(course)}
                    >
                      调整
                    </Button>
                    {!dropping && (
                      <Button
                        size="xs"
                        variant="text"
                        disabled={locked}
                        onClick={() => onEdit(course, true)}
                      >
                        撤回
                      </Button>
                    )}
                  </div>
                );
              })}
            {plan.reserve.length > 0 && (
              <>
                <h4 className="font-medium">本地备选</h4>
                <p className="text-sm text-muted">
                  仅用于直选排序，超出学校志愿数的候选不参与抽签。
                </p>
                {plan.reserve.map((course, index) => (
                  <div key={course.id} className="flex flex-wrap gap-2 items-center">
                    <p className="min-w-0 flex-1">
                      {index + 1}. {course.name} · {course.teacher}
                    </p>
                    <Button
                      size="xs"
                      variant="text"
                      disabled={locked}
                      onClick={() => onEdit(course)}
                    >
                      转为志愿
                    </Button>
                    <Button
                      size="xs"
                      variant="text"
                      disabled={locked || index === 0}
                      onClick={() => {
                        const next = [...plan.reserve];
                        [next[index - 1], next[index]] = [next[index], next[index - 1]];
                        void plan.save(plan.choices, next);
                      }}
                    >
                      上移
                    </Button>
                    <Button
                      size="xs"
                      variant="text"
                      disabled={locked}
                      onClick={() =>
                        void plan.save(
                          plan.choices,
                          plan.reserve.filter((c) => c.id !== course.id),
                        )
                      }
                    >
                      移除
                    </Button>
                  </div>
                ))}
              </>
            )}
          </div>
        </Card>
      )}
      {(writes.length > 0 || plan.canUndo) && (
        <div className="sticky bottom-2 z-10 flex flex-wrap items-center gap-2 rounded-2xl border border-separator bg-surface p-3 shadow-md">
          <p className="mr-auto text-sm">
            {removed.length} 项撤回 · {added.length} 项重报或新增
          </p>
          <Button
            size="xs"
            variant="text"
            disabled={locked || !plan.canUndo}
            onClick={() => void plan.undo()}
          >
            撤销上一步
          </Button>
          <Button
            size="xs"
            variant="text"
            disabled={plan.busy || !!pending || !draft || readOnlyManualBatch}
            onClick={() => void plan.discard()}
          >
            放弃更改
          </Button>
          <Button
            size="xs"
            disabled={locked || !!externalChange || !writes.length}
            onClick={() => setShowApply(true)}
          >
            一键应用
          </Button>
        </div>
      )}
      {showApply &&
        createPortal(
          <Dialog open headline="应用学校志愿" onClose={() => setShowApply(false)}>
            <div className="grid gap-2 max-h-[60vh] overflow-y-auto">
              <p>先撤回变更的志愿，再按指定志愿位提交。</p>
              {removed.map((c) => (
                <p key={`drop-${c.id}`}>
                  撤回第 {c.rank} 志愿 · {c.name} · {c.teacher}
                </p>
              ))}
              {added.map((c) => (
                <p key={`add-${c.id}`}>
                  提交第 {c.rank} 志愿 · {c.name} · {c.teacher}
                </p>
              ))}
              {[...byClass.values()].map(({ course, count }) => (
                <p
                  key={course.id}
                  className={remaining(course.id) <= count ? "text-danger" : "text-muted"}
                >
                  {course.name} · {course.teacher} · 需 {count} 次，本机记录剩{" "}
                  {remaining(course.id)} 次
                </p>
              ))}
              <p className="text-sm text-muted">学校网站上的操作以学校记录为准。</p>
            </div>
            <div slot="actions" className="flex gap-2">
              <Button variant="text" onClick={() => setShowApply(false)}>
                返回
              </Button>
              <Button
                disabled={locked || !!externalChange || overQuota || !writes.length}
                onClick={() => {
                  setShowApply(false);
                  void plan.apply();
                }}
              >
                确认应用
              </Button>
            </div>
          </Dialog>,
          document.body,
        )}
    </>
  );
}
