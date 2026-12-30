import { useEffect, useState } from "react";
import { Card, Button } from "material/react";
import { Table } from "../ui";
import { useCacheMode, canSelect } from "./view-mode";
import { useEnrollment } from "./use-enrollment";
import { CourseCampusWarning, OperationError, categories } from "./shared";
import { EnrollmentChoice, type EnrollmentChoiceInput } from "./EnrollmentChoice";
import { useVolunteerPlan, VolunteerPlan } from "./VolunteerPlan";
import { useLogicalNavigation } from "../logical-navigation";
export default function SelectedPage() {
  const cacheOnly = useCacheMode();
  const { snapshot: s, run, pending, errors } = useEnrollment(cacheOnly);
  const nav = useLogicalNavigation();
  const [selection, setSelection] = useState<EnrollmentChoiceInput>();
  const plan = useVolunteerPlan(s);
  const pre = s?.stage === "preselect";
  useEffect(() => {
    setSelection(undefined);
  }, [s?.context.student, s?.context.batch, s?.context.campus, s?.stage]);
  const selected = s?.selected.filter((c) => !pre || c.rank == null);
  useEffect(() => {
    if (cacheOnly || canSelect(s)) void run({ type: "selected" });
  }, [s?.loggedIn, s?.admission, cacheOnly, run]);
  return (
    <div className="grid gap-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <p className="text-muted">
          已选 {selected?.length ?? 0} 个教学班 ·{" "}
          {selected?.filter((c) => !c.isMooc).reduce((n, c) => n + (c.credits ?? 0), 0) ?? 0} 学分
        </p>
        <div className="flex gap-2">
          <Button variant="tonal" onClick={() => void nav.back()}>
            返回选课大厅
          </Button>
          <Button
            disabled={!!pending.selected || (!cacheOnly && !!s?.refreshing)}
            onClick={() => void run({ type: "selected" })}
          >
            {cacheOnly
              ? "读取已选缓存"
              : pending.selected || s?.refreshing
                ? "刷新中"
                : "刷新学校记录"}
          </Button>
        </div>
      </div>
      <OperationError message={errors.selected || errors.drop} />
      <Card variant="outlined">
        <div className="p-4">
          <Table>
            <Table.ScrollContainer>
              <Table.Content aria-label="已选课程" className="min-w-[720px]">
                <Table.Header>
                  <Table.Column isRowHeader>课程</Table.Column>
                  <Table.Column>教师</Table.Column>
                  <Table.Column>学分</Table.Column>
                  <Table.Column>时间地点</Table.Column>
                  <Table.Column>操作</Table.Column>
                </Table.Header>
                <Table.Body renderEmptyState={() => "暂无已选课程"}>
                  {selected?.map((c) => (
                    <Table.Row key={c.id}>
                      <Table.Cell>
                        <p>{c.name}</p>
                        <p className="text-xs text-muted">{c.code}</p>
                      </Table.Cell>
                      <Table.Cell>{c.teacher}</Table.Cell>
                      <Table.Cell>{c.credits ?? "未知"}</Table.Cell>
                      <Table.Cell className="max-w-[300px] whitespace-normal">
                        <p>{c.schedule || "时间地点待定"}</p>
                        <CourseCampusWarning course={c} studentCampus={s?.studentCampus} />
                      </Table.Cell>
                      <Table.Cell>
                        <Button
                          className="button-danger-soft"
                          size="xs"
                          variant="tonal"
                          disabled={
                            cacheOnly || !canSelect(s) || pre || !!s?.closed || !!s?.plan?.pending
                          }
                          onClick={() => setSelection({ course: c, drop: true })}
                        >
                          退课
                        </Button>
                        {!pre && !cacheOnly && (
                          <Button
                            size="xs"
                            variant="text"
                            onClick={() =>
                              void nav.push(
                                `/study/enrollment?${new URLSearchParams({
                                  keyword: c.code || c.name,
                                  category: categories[c.category] ? c.category : "unknown",
                                }).toString()}`,
                              )
                            }
                          >
                            比较换班
                          </Button>
                        )}
                      </Table.Cell>
                    </Table.Row>
                  ))}
                </Table.Body>
              </Table.Content>
            </Table.ScrollContainer>
          </Table>
        </div>
      </Card>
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
              onSave={plan.save}
              onClose={() => setSelection(undefined)}
            />
          )}
        </>
      )}
    </div>
  );
}
