import type { Course, CourseMark, Snapshot } from "./model";
import { courseGroups, sameCourse } from "./course-groups";

export const markColors = {
  green: "border-green-600 bg-green-500/10",
  blue: "border-blue-500 bg-blue-500/10",
  orange: "border-orange-500 bg-orange-500/10",
  red: "border-red-500 bg-red-500/10",
  purple: "border-purple-500 bg-purple-500/10",
};

export function catalogMarks(s: Snapshot | undefined, rows: Course[]) {
  const prefs = s?.catalogPrefs,
    ranking = prefs?.ranking;
  const marks = new Map<string, CourseMark & { position: number }>();
  if (
    !ranking ||
    !prefs?.scope ||
    ranking.scope !== prefs.scope ||
    !ranking.batch ||
    ranking.batch !== s?.context.batch
  )
    return marks;
  const byId = new Map(rows.map((c) => [c.id, c]));
  ranking.entries.forEach((m, i) => {
    const c = byId.get(m.id);
    if (c && m.teacher === c.teacher && m.code === c.code)
      marks.set(m.id, { ...m, position: i + 1 });
  });
  return marks;
}

export function catalogGroups(
  rows: Course[],
  s: Snapshot | undefined,
  required: (c: Course) => boolean,
  requiredFirst: boolean,
  marks?: ReturnType<typeof catalogMarks>,
) {
  const pins = new Set(s?.pins);
  const position = (c: Course) => marks?.get(c.id)?.position ?? Number.MAX_SAFE_INTEGER;
  const compare = (a: Course, b: Course) =>
    Number(pins.has(b.id)) - Number(pins.has(a.id)) || position(a) - position(b);
  const muted = s?.catalogPrefs?.muted ?? [];
  return courseGroups(rows)
    .map((group) => ({
      classes: group.sort(compare),
      muted: group.some((c) => muted.some((m) => sameCourse(c, m))),
      required: group.some(required),
    }))
    .sort(
      (a, b) =>
        Number(a.muted) - Number(b.muted) ||
        (requiredFirst ? Number(b.required) - Number(a.required) : 0) ||
        compare(a.classes[0], b.classes[0]),
    );
}
