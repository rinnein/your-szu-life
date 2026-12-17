/** @vitest-environment jsdom */
import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import ExamsPage from "./ExamsPage";
import { mockEnrollmentExams } from "../demo/fixtures/enrollment";
import type { ExamReport } from "./model";

const enrollment = vi.hoisted(() => ({
  snapshot: null as unknown,
  pending: {} as Record<string, number>,
  errors: {} as Record<string, string>,
  run: vi.fn(),
}));

vi.mock("./use-enrollment", () => ({
  useEnrollment: () => ({
    snapshot: enrollment.snapshot,
    pending: enrollment.pending,
    errors: enrollment.errors,
    run: enrollment.run,
  }),
}));

vi.mock("../logical-navigation", () => ({
  nativeRuntime: () => false,
  isChildDocument: () => false,
  useLogicalNavigation: () => ({
    push: vi.fn(),
    replace: vi.fn(),
    back: vi.fn(),
    canBack: true,
  }),
}));

const snapshotWith = (exams: ExamReport | null) => ({
  context: { student: "20250001", term: "2026-2027-1", batch: "", campus: "" },
  exams,
});

describe("ExamsPage", () => {
  beforeEach(() => {
    enrollment.snapshot = snapshotWith(mockEnrollmentExams);
    enrollment.pending = {};
    enrollment.errors = {};
    enrollment.run.mockReset();
    enrollment.run.mockResolvedValue({ count: 2, term: "2026-2027-1", path: "/tmp/x.ics" });
  });
  afterEach(cleanup);

  it("显示已安排考试、考场座位与未安排课程", () => {
    render(<ExamsPage />);

    expect(screen.getByText("已安排考试")).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "编译原理" })).toBeInTheDocument();
    expect(screen.getByText("2027年01月04日(星期一)14:00-15:30")).toBeInTheDocument();
    expect(screen.getByText(/03105030/)).toBeInTheDocument();
    expect(screen.getAllByText(/座位 18/).length).toBeGreaterThanOrEqual(1);
    expect(screen.getByText("未安排考试")).toBeInTheDocument();
    expect(screen.getByText("计算机网络")).toBeInTheDocument();
  });

  it("切换学期后重新查询该学期", () => {
    const { container } = render(<ExamsPage />);
    const select = container.querySelector("m-select");
    expect(select).not.toBeNull();
    fireEvent(select!, new CustomEvent("change", { detail: { value: "2025-2026-2" } }));
    expect(enrollment.run).toHaveBeenCalledWith({
      type: "exams",
      term: "2025-2026-2",
      refresh: false,
    });
  });

  it("刷新会强制重新拉取", () => {
    render(<ExamsPage />);
    fireEvent.click(screen.getByRole("button", { name: "刷新" }));
    expect(enrollment.run).toHaveBeenCalledWith({
      type: "exams",
      term: "2026-2027-1",
      refresh: true,
    });
  });

  it("没有缓存时自动查询一次", async () => {
    enrollment.snapshot = snapshotWith(null);
    render(<ExamsPage />);
    await waitFor(() =>
      expect(enrollment.run).toHaveBeenCalledWith({
        type: "exams",
        term: undefined,
        refresh: false,
      }),
    );
    expect(enrollment.run).toHaveBeenCalledTimes(1);
  });

  it("加载中显示骨架而不显示空态", () => {
    enrollment.snapshot = snapshotWith(null);
    enrollment.pending = { exams: 1 };
    render(<ExamsPage />);
    expect(screen.getByRole("status", { name: "正在加载考试安排" })).toBeInTheDocument();
    expect(screen.queryByText("还没有考试安排")).toBeNull();
    expect(enrollment.run).not.toHaveBeenCalled();
  });

  it("一键添加全部待考与单个考试到系统日历", async () => {
    render(<ExamsPage />);
    fireEvent.click(screen.getByRole("button", { name: "添加到日历" }));
    await waitFor(() =>
      expect(enrollment.run).toHaveBeenCalledWith(
        { type: "openCalendar", ids: undefined },
        "calendar",
      ),
    );
    const card = screen.getByLabelText("编译原理考试安排");
    fireEvent.click(within(card).getByRole("button", { name: "将编译原理添加到系统日历" }));
    await waitFor(() =>
      expect(enrollment.run).toHaveBeenCalledWith(
        { type: "openCalendar", ids: [mockEnrollmentExams.items[0].id] },
        "calendar",
      ),
    );
  });

  it("已结束的考试不显示添加按钮", () => {
    const past: ExamReport = {
      ...mockEnrollmentExams,
      items: [
        {
          ...mockEnrollmentExams.items[0],
          id: "past",
          date: "2020-01-04",
          startAt: new Date(2020, 0, 4, 14, 0).getTime(),
          endAt: new Date(2020, 0, 4, 15, 30).getTime(),
        },
      ],
    };
    enrollment.snapshot = snapshotWith(past);
    render(<ExamsPage />);
    expect(screen.getByText("已结束")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "将编译原理添加到系统日历" })).toBeNull();
    expect(screen.getByRole("button", { name: "添加到日历" })).toBeDisabled();
  });
});
