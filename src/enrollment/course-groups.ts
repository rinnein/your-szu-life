import type { Course } from "./model";

export const courseName = (name: string) =>
  name
    .trim()
    .replace(/\s+/g, " ")
    .toLowerCase()
    .replace(/^[（(【](?:mooc|线上|慕课)[）)】]|[（(【](?:mooc|线上|慕课)[）)】]$/g, "")
    .trim();

export function sameCourse(a: Course, b: Course) {
  return (
    a.id === b.id ||
    (!!a.code && a.code === b.code) ||
    (!!courseName(a.name) && courseName(a.name) === courseName(b.name))
  );
}

export function samePreferenceGroup(a: Course, b: Course) {
  if (["TYKC", "XGXK"].includes(a.category) || ["TYKC", "XGXK"].includes(b.category))
    return a.category === b.category;
  return sameCourse(a, b);
}

export function sameVolunteer(a: Course, b: Course) {
  const aLabs = [...a.testIds].sort();
  const bLabs = [...b.testIds].sort();
  return (
    a.id === b.id &&
    a.rank === b.rank &&
    aLabs.length === bLabs.length &&
    aLabs.every((id, index) => id === bLabs[index])
  );
}

export function courseGroups(courses: Course[]) {
  const groups: Course[][] = [];
  for (const course of courses) {
    const matching = groups.filter((group) => group.some((member) => sameCourse(course, member)));
    const first = matching[0];
    if (!first) {
      groups.push([course]);
      continue;
    }
    first.push(course);
    for (const other of matching.slice(1)) {
      first.push(...other);
      groups.splice(groups.indexOf(other), 1);
    }
  }
  return groups;
}

export function saturated(c: Course) {
  return c.firstCount != null && c.capacity != null && c.capacity > 0 && c.firstCount >= c.capacity;
}
