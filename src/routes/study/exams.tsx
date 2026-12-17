import { createFileRoute } from "@tanstack/react-router";
import ExamsPage from "../../enrollment/ExamsPage";
export const Route = createFileRoute("/study/exams")({
  head: () => ({ meta: [{ title: "考试安排" }] }),
  component: ExamsPage,
});
