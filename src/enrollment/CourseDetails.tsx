import { Button, Dialog } from "material/react";
import { createPortal } from "react-dom";
import { useLogicalNavigation } from "../logical-navigation";
import { aggregateCourses, buildTree, creditSummary, number } from "./academic/tree";
import { courseName } from "./course-groups";
import {
  overlapLabel,
  conflicts,
  timetable,
  type Academic,
  type Campus,
  type Course,
} from "./model";
import { CourseCampusWarning } from "./shared";

export function CourseDetails({
  detail,
  academic,
  scheduled,
  studentCampus,
  close,
}: {
  detail: { type: "plan" | "conflict"; courses: Course[] };
  academic?: Academic | null;
  scheduled: Course[];
  studentCampus?: Campus | null;
  close: () => void;
}) {
  const nav = useLogicalNavigation();
  const course = detail.courses[0];
  const tree = academic && buildTree(academic);
  const matches = tree
    ? aggregateCourses(tree, tree.root).filter((row) =>
        detail.courses.some(
          (c) =>
            (!!c.code && c.code === row.code) ||
            row.names.some((n) => courseName(n) === courseName(c.name)),
        ),
      )
    : [];
  const path = (id: string) => {
    const names: string[] = [];
    const seen = new Set<string>();
    let node = tree?.nodes.get(id);
    while (node && !seen.has(node.id)) {
      names.unshift(node.label);
      seen.add(node.id);
      node = node.parent ? tree?.nodes.get(node.parent) : undefined;
    }
    return names.join(" / ");
  };
  const ours = timetable([course], []).slots;
  const clashes = timetable(scheduled, []).slots.flatMap((other) =>
    ours
      .filter((slot) => conflicts(slot, other))
      .map((slot) => ({
        name: other.course.name,
        day: "一二三四五六日"[slot.day - 1],
        time: overlapLabel(slot, other),
        weeks: slot.weeks.filter((w) => other.weeks.includes(w)).join("、"),
      })),
  );
  return createPortal(
    <Dialog
      open
      headline={detail.type === "plan" ? `${course.name} · 培养方案` : `${course.name} · 课表冲突`}
      onClose={close}
    >
      <div className="grid max-h-[65vh] gap-4 overflow-y-auto">
        {detail.type === "plan" ? (
          <>
            {!academic ? (
              <p>尚未读取学业完成数据。</p>
            ) : !matches.length ? (
              <p>当前培养方案未匹配此课程。</p>
            ) : (
              <>
                <p className="text-sm text-muted">
                  更新于 {new Date(academic.updatedAt).toLocaleString()}
                </p>
                {matches.map((row) => (
                  <section key={row.id} className="grid gap-2 border-b border-separator pb-3">
                    <h3 className="font-semibold">
                      {row.names.join(" / ")} · {row.code}
                    </h3>
                    <p className="text-sm">
                      {detail.courses.some((c) => c.code === row.code)
                        ? "课程号匹配"
                        : "同名课程，可能相关"}
                      {" · "}
                      {row.types.join(" / ")}
                      {" · "}
                      {row.statuses.join(" / ")}
                    </p>
                    <p className="text-sm">
                      方案 {row.credits.join(" / ") || "未知"} 学分 · 开课{" "}
                      {course.credits ?? "未知"} 学分
                    </p>
                    {row.groups.map((group) => {
                      const data = tree?.nodes.get(group.id)?.row ?? {};
                      const required = number(data.YQXF);
                      const done = number(data.WCXF);
                      return (
                        <p key={group.id} className="text-sm">
                          {path(group.id)} · {creditSummary(data)}
                          {required !== null &&
                            done !== null &&
                            ` · 尚缺 ${Math.max(0, required - done)} 学分`}
                        </p>
                      );
                    })}
                  </section>
                ))}
              </>
            )}
          </>
        ) : (
          <>
            <p>{course.schedule || "上课时间尚未安排"}</p>
            <CourseCampusWarning course={course} studentCampus={studentCampus} />
            {clashes.map((c, i) => (
              <p key={i} className="text-danger">
                {c.name} · 星期{c.day} {c.time} · 第 {c.weeks} 周
              </p>
            ))}
            {!clashes.length && (
              <p>
                {course.conflict
                  ? "学校标记有冲突，当前课表未能定位重叠时段。"
                  : "当前课表未发现可解析的冲突时段。"}
              </p>
            )}
          </>
        )}
      </div>
      <div slot="actions" className="flex gap-2">
        {detail.type === "plan" && (
          <Button variant="tonal" onClick={() => void nav.push("/study/academic")}>
            打开学业完成查询
          </Button>
        )}
        <Button onClick={close}>关闭</Button>
      </div>
    </Dialog>,
    document.body,
  );
}
