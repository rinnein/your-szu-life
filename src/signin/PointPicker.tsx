/**
 * 签到地点选择：默认点（后端解析链）+ 已记录定位点 + 内置楼栋 + 手动 GPS 定位。
 */
import { useEffect, useMemo, useRef } from "react";
import * as tauriCore from "@tauri-apps/api/core";
import { Button, LoadingIndicator, Select, SelectOption } from "material/react";
import { LuLocateFixed, LuTrash2 } from "react-icons/lu";
import { Chip, toast } from "../ui";
import { errorMessage, type Async } from "../async-state";
import { usePending } from "../use-pending";
import { formatLocationNote, locateCurrentPosition } from "./locate";
import type { Building, ResolvedPoint, SavedPoint } from "./types";
import { isProvisional } from "./types";
import { defaultPointLabel, type PointSelection } from "./point-selection";

interface PointPickerProps {
  courseName: string;
  buildings: Building[];
  /** 楼栋列表读取失败时提示「内置地点不可用」，而不是静默只剩默认项。 */
  buildingsFailed?: boolean;
  savedPoints: SavedPoint[];
  onPointSaved: (point: SavedPoint) => void;
  onPointDeleted: (id: string) => void;
  /** 默认点解析结果（上次成功 → 课表 → 兜底），只用于展示；非雷达场景为 null。 */
  resolved: Async<ResolvedPoint | null>;
  value: PointSelection;
  onChange: (selection: PointSelection) => void;
}

function readSelectValue(event: unknown): string {
  const detail = (event as { detail?: { value?: unknown } }).detail?.value;
  const target = (event as { target?: { value?: unknown } }).target?.value;
  return typeof detail === "string" ? detail : typeof target === "string" ? target : "default";
}

function normalizeCourse(value: string): string {
  return value.replace(/\s/g, "").toLowerCase();
}

function selectionLabel(selection: PointSelection, resolved: Async<ResolvedPoint | null>): string {
  switch (selection.kind) {
    case "default":
      return defaultPointLabel(resolved.status === "ready" ? resolved.data : null, resolved.status);
    case "building":
      return selection.label;
    case "saved":
    case "custom":
      return `${selection.label} (${selection.latitude.toFixed(5)}, ${selection.longitude.toFixed(5)})`;
  }
}

export function PointPicker({
  courseName,
  buildings,
  buildingsFailed,
  savedPoints,
  onPointSaved,
  onPointDeleted,
  resolved,
  value,
  onChange,
}: PointPickerProps) {
  const pending = usePending();
  const locating = pending.isPending("locate");
  const live = useRef(true);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);

  const orderedSavedPoints = useMemo(() => {
    const target = normalizeCourse(courseName);
    if (!target) return savedPoints;
    const mine: SavedPoint[] = [];
    const others: SavedPoint[] = [];
    for (const point of savedPoints) {
      if (normalizeCourse(point.courseName) === target) {
        mine.push(point);
      } else {
        others.push(point);
      }
    }
    return [...mine, ...others];
  }, [savedPoints, courseName]);

  const locate = async () => {
    const outcome = await pending.run("locate", async () => {
      const reading = await locateCurrentPosition();
      const saved = await tauriCore.invoke<SavedPoint>("signin_save_point", {
        courseName,
        latitude: reading.latitude,
        longitude: reading.longitude,
        isWgs84: reading.isWgs84,
      });
      return { reading, saved };
    });
    if (outcome.ok) {
      const { reading, saved } = outcome.value;
      onPointSaved(saved);
      if (live.current) {
        onChange({
          kind: "saved",
          pointId: saved.id,
          label: saved.name,
          latitude: saved.latitudeGcj02,
          longitude: saved.longitudeGcj02,
        });
      }
      toast.success(`已定位并记录为「${saved.name}」`, {
        description: formatLocationNote(reading),
      });
    } else if (!outcome.skipped) {
      toast.danger("定位失败", { description: errorMessage(outcome.error) });
    }
  };

  const removeSavedPoint = async (point: SavedPoint) => {
    const outcome = await pending.run(`delete:${point.id}`, () =>
      tauriCore.invoke<boolean>("signin_delete_saved_point", { id: point.id }),
    );
    if (outcome.ok) {
      onPointDeleted(point.id);
      if (live.current && value.kind === "saved" && value.pointId === point.id) {
        onChange({ kind: "default" });
      }
      toast.success(`已删除定位点「${point.name}」`);
    } else if (!outcome.skipped) {
      toast.danger("删除定位点失败", { description: errorMessage(outcome.error) });
    }
  };

  const selectValue =
    value.kind === "saved"
      ? `s:${value.pointId}`
      : value.kind === "custom"
        ? "custom"
        : value.kind === "building"
          ? `b${value.buildingId}`
          : "default";

  const selectOptionsKey = orderedSavedPoints.map((point) => point.id).join(",");

  return (
    <div className="flex flex-col gap-3" data-testid="point-picker">
      <Select
        key={selectOptionsKey}
        label="签到地点"
        aria-label="选择签到地点"
        className="w-full"
        value={selectValue}
        disabled={locating}
        onChange={(event: unknown) => {
          const picked = readSelectValue(event);
          if (picked === "custom") return;
          if (picked.startsWith("s:")) {
            const pointId = picked.slice(2);
            const point = savedPoints.find((item) => item.id === pointId);
            if (point) {
              onChange({
                kind: "saved",
                pointId: point.id,
                label: point.name,
                latitude: point.latitudeGcj02,
                longitude: point.longitudeGcj02,
              });
            }
            return;
          }
          if (picked.startsWith("b")) {
            const buildingId = Number(picked.slice(1));
            const building = buildings.find((item) => item.id === buildingId);
            if (building) {
              onChange({ kind: "building", buildingId, label: building.name });
            }
            return;
          }
          onChange({ kind: "default" });
        }}
      >
        <SelectOption value="default">{selectionLabel({ kind: "default" }, resolved)}</SelectOption>
        {orderedSavedPoints.map((point) => (
          <SelectOption key={point.id} value={`s:${point.id}`}>
            {point.name}
          </SelectOption>
        ))}
        {buildings.map((building) => (
          <SelectOption key={building.id} value={`b${building.id}`}>
            {isProvisional(building) ? `${building.name}（坐标待校准）` : building.name}
          </SelectOption>
        ))}
        {value.kind === "custom" && (
          <SelectOption value="custom">{selectionLabel(value, resolved)}</SelectOption>
        )}
      </Select>

      <p className="status-line" data-testid="point-label">
        将提交：{selectionLabel(value, resolved)}
        {resolved.status === "error" && "；默认地点解析失败，将按后端默认链提交"}
        {buildingsFailed && "；内置地点列表不可用，可手动定位当前位置"}
      </p>

      <div>
        <Button variant="tonal" disabled={locating} onClick={() => void locate()}>
          {locating ? <LoadingIndicator size={16} /> : <LuLocateFixed aria-hidden="true" />}
          {locating ? "正在定位…" : "定位当前位置"}
        </Button>
      </div>

      {orderedSavedPoints.length > 0 && (
        <div className="flex flex-col gap-2" data-testid="saved-points-section">
          <span className="text-xs font-medium text-muted">已记录定位点</span>
          <ul aria-label="已记录定位点" className="flex max-h-40 flex-col gap-1.5 overflow-y-auto">
            {orderedSavedPoints.map((point) => {
              const selected = value.kind === "saved" && value.pointId === point.id;
              const deleting = pending.isPending(`delete:${point.id}`);
              return (
                <li
                  key={point.id}
                  className="flex items-center justify-between gap-2 rounded-inner border border-separator px-3 py-2"
                >
                  <button
                    type="button"
                    className="flex min-w-0 flex-1 flex-col items-start gap-0.5 text-left"
                    onClick={() =>
                      onChange({
                        kind: "saved",
                        pointId: point.id,
                        label: point.name,
                        latitude: point.latitudeGcj02,
                        longitude: point.longitudeGcj02,
                      })
                    }
                  >
                    <span className="flex w-full items-center gap-1.5 text-sm font-medium">
                      <span className="truncate">{point.name}</span>
                      {selected && (
                        <Chip size="sm" color="accent" variant="soft">
                          已选
                        </Chip>
                      )}
                    </span>
                    <span className="text-xs text-muted tabular-nums">
                      {point.latitudeGcj02.toFixed(5)}, {point.longitudeGcj02.toFixed(5)}
                    </span>
                  </button>
                  <Button
                    variant="text"
                    disabled={deleting || locating}
                    aria-label={`删除定位点 ${point.name}`}
                    onClick={() => void removeSavedPoint(point)}
                  >
                    {deleting ? <LoadingIndicator size={14} /> : <LuTrash2 aria-hidden="true" />}
                    删除
                  </Button>
                </li>
              );
            })}
          </ul>
        </div>
      )}
    </div>
  );
}
