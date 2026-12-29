import { createFileRoute } from "@tanstack/react-router";
import CampusPaymentsPage from "../../../CampusPaymentsPage";
export const Route = createFileRoute("/life/campus-payments")({
  head: () => ({ meta: [{ title: "生活" }] }),
  component: CampusPaymentsPage,
});
