import type { ReactNode } from "react";
import { useDebugMode } from "../shell/use-debug-mode";
import { Chip } from "./Chip";

/** 仅在调试模式下显示内容的卡片，使用调试主题色；开关由组件自身读取。 */
export function DebugCard({
  children,
  title,
  className,
}: {
  children: ReactNode;
  title?: ReactNode;
  className?: string;
}) {
  const { enabled } = useDebugMode();
  if (!enabled) return null;
  return (
    <div
      className={`grid grid-cols-[minmax(0,1fr)] gap-3 rounded-xl border border-warning/40 bg-warning-soft p-4 ${className ?? ""}`}
      data-debug-card=""
    >
      <div className="flex flex-wrap items-center gap-2">
        <Chip color="warning" size="sm">
          调试选项
        </Chip>
        {title && <span className="text-sm font-medium text-foreground">{title}</span>}
      </div>
      {children}
    </div>
  );
}
