import { Checkbox, Toolbar } from "material/react";
import { LuMonitor, LuSquarePlay, LuUser, LuUsers, LuVideo } from "react-icons/lu";
import type { Angle } from "./useWatchSources";

/** 码流名称 → 工具栏图标。 */
function streamIcon(name: string): React.ReactNode {
  if (name.includes("教师")) return <LuUser aria-hidden="true" />;
  if (name.includes("学生")) return <LuUsers aria-hidden="true" />;
  if (name.includes("电脑")) return <LuMonitor aria-hidden="true" />;
  if (name.includes("主")) return <LuSquarePlay aria-hidden="true" />;
  return <LuVideo aria-hidden="true" />;
}

/** m3 工具栏：多选 Checkbox 选择当前显示哪些码流画面。 */
export function AngleToolbar({
  angles,
  visible,
  onToggle,
}: {
  angles: Angle[];
  visible: string[];
  onToggle: (key: string, checked: boolean) => void;
}) {
  return (
    <Toolbar variant="docked" className="mt-3" aria-label="画面选择">
      {angles.map((angle) => (
        <label key={angle.key} className="flex cursor-pointer select-none items-center gap-1.5">
          <Checkbox
            checked={visible.includes(angle.key)}
            onChange={(e: CustomEvent<{ checked: boolean }>) => {
              onToggle(angle.key, e.detail?.checked ?? (e.target as HTMLInputElement).checked);
            }}
            aria-label={`${visible.includes(angle.key) ? "隐藏" : "显示"}${angle.name}`}
          />
          <span className="flex items-center gap-1 text-xs text-foreground">
            {streamIcon(angle.name)}
            {angle.name}
          </span>
        </label>
      ))}
    </Toolbar>
  );
}
