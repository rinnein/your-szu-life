import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { Button, Dialog } from "material/react";
import { samePreferenceGroup, saturated } from "./course-groups";
import type { Course } from "./model";
import { CourseCampusWarning, OperationError } from "./shared";
import { useEnrollment } from "./use-enrollment";

export type EnrollmentChoiceInput = { course: Course; old?: Course; drop?: boolean };

export function EnrollmentChoice({
  selection,
  onClose,
  onSave,
}: {
  selection: EnrollmentChoiceInput;
  onClose: () => void;
  onSave: (choices: Course[], reserve: Course[]) => Promise<unknown>;
}) {
  const { snapshot: s, run, pending, errors } = useEnrollment();
  const { course, old, drop } = selection;
  const pre = s?.stage === "preselect";
  const choices = s?.plan?.draft?.choices ?? s?.selected.filter((c) => c.rank) ?? [];
  const reserve = s?.plan?.reserve ?? [];
  const own = choices.find((c) => c.id === course.id);
  const limit = course.category === "XGXK" ? 6 : 3;
  const [ranks, setRanks] = useState<number[]>();
  const [selectedRank, setRank] = useState<number>();
  const [labs, setLabs] = useState<Course[][]>([]);
  const [labIds, setLabIds] = useState<Record<number, string>>({});
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    let open = true;
    if (pre && !drop)
      void run<number[]>({ type: "volunteerRanks", course }).then((v) => {
        if (open) setRanks(v);
      });
    if (course.hasTest && !drop)
      void run<Course[][]>({ type: "labs", course }).then((v) => {
        if (!open || !v) return;
        setLabs(v);
        setLabIds(
          Object.fromEntries(
            v.flatMap((group, i) => {
              const current = group.find((c) => course.testIds.includes(c.id));
              return current ? [[i, current.id]] : [];
            }),
          ),
        );
      });
    return () => {
      open = false;
    };
  }, [course, pre, drop, run]);
  const occupied = choices.find(
    (c) => samePreferenceGroup(c, course) && c.rank === selectedRank && c.id !== course.id,
  );
  const baseline = s?.plan?.draft?.baseline ?? s?.selected ?? [];
  const vacated = (rank: number) =>
    baseline.some(
      (c) =>
        samePreferenceGroup(c, course) &&
        c.rank === rank &&
        !choices.some((d) => d.id === c.id && d.rank === rank),
    );
  const incomplete = course.hasTest && (!labs.length || labs.some((_, i) => !labIds[i]));
  const save = async (localOnly = false) => {
    setSaving(true);
    setError("");
    try {
      const target = { ...course, testIds: Object.values(labIds), rank: selectedRank };
      let ok: unknown;
      if (pre) {
        if (localOnly)
          ok = await onSave(
            choices.filter((c) => c.id !== course.id),
            [...reserve.filter((c) => c.id !== course.id), { ...target, rank: null }],
          );
        else if (drop)
          ok = await onSave(
            choices.filter((c) => c.id !== course.id),
            reserve,
          );
        else {
          const other = occupied && own ? [{ ...occupied, rank: own.rank }] : [];
          ok = await onSave(
            [
              ...choices.filter((c) => c.id !== course.id && c.id !== occupied?.id),
              ...other,
              target,
            ],
            reserve.filter((c) => c.id !== course.id),
          );
        }
      } else
        ok = await run(
          drop
            ? { type: "drop", course, confirmed: true }
            : { type: "selectOnce", context: s?.context, course: target, oldCourse: old ?? null },
        );
      if (ok) onClose();
      else if (pre) setError("草稿保存失败，请检查选课页提示。");
    } finally {
      setSaving(false);
    }
  };
  return createPortal(
    <Dialog
      open
      headline={`${course.name} · ${drop ? "撤回" : pre ? "选择志愿" : old ? "换班" : "选课"}`}
      onClose={() => !saving && onClose()}
    >
      <div className="grid max-h-[65vh] gap-3 overflow-y-auto">
        <p>
          {course.section || course.id} · {course.teacher || "教师待定"}
        </p>
        <p className="text-sm text-muted">{course.schedule || "时间地点未安排"}</p>
        <CourseCampusWarning course={course} studentCampus={s?.studentCampus} />
        <OperationError
          message={
            error || errors.selectOnce || errors.drop || errors.labs || errors.volunteerRanks
          }
        />
        {old && (
          <p className="text-sm">
            原班 {old.section || old.id} · {old.teacher} · {old.schedule}
            。确认后会先退原班，原名额可能无法恢复。
          </p>
        )}
        {drop && (
          <p>
            {pre ? "保存后释放本地志愿位。其余志愿保留原位。" : "退课成功后，原名额可能无法恢复。"}
          </p>
        )}
        {pre && !drop && (
          <>
            <div className="flex flex-wrap gap-2" aria-label="志愿位">
              {Array.from({ length: limit }, (_, i) => i + 1).map((rank) => {
                const occupant = choices.find(
                  (c) => c.rank === rank && samePreferenceGroup(c, course),
                );
                const available =
                  ranks?.includes(rank) ||
                  vacated(rank) ||
                  (!!own && !!occupant) ||
                  own?.rank === rank;
                return (
                  <Button
                    key={rank}
                    variant={rank === selectedRank ? "filled" : "tonal"}
                    disabled={saving || !available || (!!occupant && !own)}
                    onClick={() => setRank(rank)}
                  >
                    第 {rank} 志愿 ·{" "}
                    {occupant ? occupant.teacher || occupant.section || occupant.name : "空位"}
                  </Button>
                );
              })}
            </div>
            {!!pending.volunteerRanks && (
              <p className="text-sm text-muted">正在读取学校可用志愿位</p>
            )}
            {occupied && <p>保存后将与 {occupied.teacher || occupied.name} 交换志愿位。</p>}
            {selectedRank !== undefined && selectedRank > 1 && saturated(course) && (
              <p className="text-danger">第一志愿人数已达容量，按当前人数此志愿无法中签。</p>
            )}
            <p className="text-sm text-muted">
              本地备选仅用于直选排序，超出学校志愿数的候选不参与抽签。
            </p>
          </>
        )}
        {!drop &&
          labs.map((group, i) => (
            <div key={i} className="flex flex-wrap gap-2">
              <p className="basis-full text-sm">关联实验班 {i + 1}</p>
              {group.map((lab) => (
                <Button
                  key={lab.id}
                  disabled={saving}
                  variant={labIds[i] === lab.id ? "filled" : "tonal"}
                  onClick={() => setLabIds((ids) => ({ ...ids, [i]: lab.id }))}
                >
                  {lab.teacher} · {lab.schedule}
                </Button>
              ))}
            </div>
          ))}
      </div>
      <div slot="actions" className="flex flex-wrap gap-2">
        <Button disabled={saving} variant="text" onClick={onClose}>
          返回
        </Button>
        {pre && !drop && (
          <Button variant="tonal" disabled={saving || incomplete} onClick={() => void save(true)}>
            {own ? "转为本地备选" : "加入本地备选"}
          </Button>
        )}
        <Button
          disabled={
            saving ||
            !!s?.closed ||
            !!s?.plan?.pending ||
            (!drop && (incomplete || (pre && (!selectedRank || (!!occupied && !own)))))
          }
          onClick={() => void save()}
        >
          {saving ? "处理中" : pre ? "保存草稿" : drop ? "确认退课" : old ? "确认换班" : "确认选课"}
        </Button>
      </div>
    </Dialog>,
    document.body,
  );
}
