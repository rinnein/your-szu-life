/** @vitest-environment jsdom */
import { render, cleanup } from "@testing-library/react";
import { afterEach, it, expect } from "vite-plus/test";
import { TimetableGrid, layoutDay } from "./TimetableGrid";
import type { ClockRange } from "./periods";

afterEach(cleanup);
const item = (clock: ClockRange) => ({ key: String(clock), clock, dayIndex: 0, content: "课" });
it("keeps each overlapping interval at its own time and reuses released lanes", () => {
  const positions = layoutDay([
    item([600, 660]),
    item([540, 600]),
    item([560, 580]),
    item([580, 620]),
  ]);
  expect(positions.map((p) => [p.lane, p.lanes])).toEqual([
    [0, 2],
    [1, 2],
    [1, 2],
    [0, 2],
  ]);
  expect(layoutDay([item([600, 620]), item([620, 630])]).map((p) => p.lanes)).toEqual([1, 1]);
});
it("extends both ends and scales a lunch class in minutes", () => {
  const { container } = render(
    <TimetableGrid
      days={[{ key: "1", label: "周一" }]}
      items={[item([420, 450]), item([765, 800]), item([1305, 1380])]}
    />,
  );
  const block = container.querySelector<HTMLElement>('[data-start="765"]')!;
  expect(parseFloat(block.style.top)).toBeCloseTo((345 / 960) * 100);
  expect(parseFloat(block.style.height)).toBeCloseTo((35 / 960) * 100);
});
