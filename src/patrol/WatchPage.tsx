import { useState } from "react";
import { useSearch } from "@tanstack/react-router";
import { createPortal } from "react-dom";
import { Button, Card, LoadingIndicator } from "material/react";
import { LuDownload, LuRotateCw } from "react-icons/lu";
import { toast } from "../ui";
import { PageSurface } from "../shell/PageSurface";
import { TopAppBar } from "../shell/TopAppBar";
import { AuthGate } from "../shell/AuthGate";
import { AngleToolbar } from "./AngleToolbar";
import { DownloadManagerView } from "./DownloadManagerPage";
import { DownloadSection } from "./DownloadSection";
import { formatDuration } from "./format";
import { PlayerTile } from "./PlayerTile";
import { useWatchSources, type Angle } from "./useWatchSources";

export default function WatchPage() {
  const { liveId, course, semesterName, teacher, title, liveState } = useSearch({
    from: "/study/patrol_/watch",
  });
  const isLive = liveState === 2;
  const {
    loading,
    error,
    streams,
    angles,
    slots,
    visible,
    subtitleUrl,
    subtitleTextRef,
    refreshUrl,
    toggleVisible,
    reload,
  } = useWatchSources(liveId, isLive);
  const [managerOpen, setManagerOpen] = useState(false);

  const visibleAngles = visible
    .map((key) => angles.find((a) => a.key === key))
    .filter((a): a is Angle => Boolean(a));

  const toggleChecked = (key: string, checked: boolean) => {
    if (!checked && visible.length === 1) toast.info("至少保留一个画面");
    else toggleVisible(key, checked);
  };

  return (
    <AuthGate>
      <PageSurface maxWidth="2xl">
        <TopAppBar
          title={title || (isLive ? "课堂直播" : "课堂回放")}
          description={`${course ?? ""}${course ? " · " : ""}${
            isLive ? "直播中" : streams ? `时长 ${formatDuration(streams.duration)}` : "回放"
          }`}
          actions={
            <button
              type="button"
              data-webview-navigation
              className="top-app-bar-icon-button top-app-bar-downloads"
              aria-label="打开录像下载管理"
              title="录像下载管理"
              onClick={() => setManagerOpen(true)}
            >
              <LuDownload aria-hidden="true" size={20} />
            </button>
          }
        />

        {loading ? (
          <div className="py-16 text-center text-sm text-muted flex items-center justify-center gap-2">
            <LoadingIndicator size={16} /> 正在获取播放地址…
          </div>
        ) : error ? (
          <Card variant="outlined" className="p-4">
            <div className="flex items-start justify-between gap-3">
              <div className="text-sm text-foreground">
                <div className="font-medium mb-1">{isLive ? "直播暂不可用" : "回放暂不可用"}</div>
                <div className="text-xs text-muted break-all">{error}</div>
              </div>
              <Button variant="text" onClick={reload} aria-label="重试">
                <LuRotateCw aria-hidden="true" /> 重试
              </Button>
            </div>
          </Card>
        ) : angles.length === 0 ? (
          <div className="py-16 text-center text-sm text-muted">没有可用的画面</div>
        ) : (
          <>
            {/* 全部可见画面等大展示 */}
            <div
              className="grid gap-2"
              style={{
                gridTemplateColumns: `repeat(${Math.min(visibleAngles.length, 2)}, minmax(0, 1fr))`,
              }}
              data-testid="patrol-player"
            >
              {visibleAngles.map((angle, index) => (
                <PlayerTile
                  key={`${liveId}:${slots[index].id}`}
                  angle={angle}
                  groupId={liveId}
                  isLive={isLive}
                  subtitleUrl={subtitleUrl}
                  primary={index === 0}
                  refreshUrl={refreshUrl}
                />
              ))}
            </div>

            <AngleToolbar angles={angles} visible={visible} onToggle={toggleChecked} />

            {streams && (
              <DownloadSection
                streams={streams}
                title={title}
                course={course}
                semesterName={semesterName}
                teacher={teacher}
                subtitleTextRef={subtitleTextRef}
              />
            )}
          </>
        )}
      </PageSurface>

      {/* 下载管理覆盖层：不导航，播放实例保持挂载、进度继续 */}
      {managerOpen &&
        createPortal(
          <div className="fixed inset-0 z-50 flex flex-col bg-surface">
            <TopAppBar
              title="录像下载管理"
              description="巡课录像下载任务：进度、暂停与删除"
              backLabel="返回播放"
              onBack={() => setManagerOpen(false)}
            />
            <div className="flex-1 overflow-y-auto">
              <DownloadManagerView />
            </div>
          </div>,
          document.body,
        )}
    </AuthGate>
  );
}
