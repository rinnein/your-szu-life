import { useCallback, useState } from "react";
import { createPortal } from "react-dom";
import { Button, Card, Dialog, Progress } from "material/react";
import { LuDownload } from "react-icons/lu";
import { toast } from "../ui";
import { useFileManagerState } from "../file-manager/useFileManagerState";
import { downloadUrls, invokeDownload, type JxxkLessonStreams } from "./api";
import { formatBytes, formatDuration } from "./format";
import { useJxxkDownloads } from "./useDownloads";
import type { Angle } from "./useWatchSources";

/** 录像下载区：各画面的下载按钮、进度与确认对话框。 */
export function DownloadSection({
  streams,
  title,
  course,
  semesterName,
  teacher,
  subtitleTextRef,
}: {
  streams: JxxkLessonStreams;
  title?: string;
  course?: string;
  semesterName?: string;
  teacher?: string;
  subtitleTextRef: { readonly current: string | null };
}) {
  const { tasks: downloads } = useJxxkDownloads();
  const { state: fileManagerState } = useFileManagerState();
  const downloadDir = fileManagerState?.modules.find((module) => module.id === "jxxk")?.path;
  const [confirmStream, setConfirmStream] = useState<{
    name: string;
    streamNo: string | null;
  } | null>(null);

  const startDownload = useCallback(
    async (angle: Angle) => {
      const stream = streams.streams.find(
        (s) => (s.streamNo || s.streamLabel || s.name) === angle.key,
      );
      // 文件按「视频源角度.mp4」命名，归入选集目录。
      const fileName = `${angle.name}.mp4`;
      try {
        // 后台任务化：立即返回任务 id，进度在下载管理页与本页同步展示。
        await invokeDownload({
          fileUrl: angle.playUrl,
          fileName,
          semesterName: semesterName ?? "",
          courseName: course ?? "巡课录像",
          teacherName: teacher ?? "",
          lessonName: title ?? angle.name,
          streamName: angle.name,
          streamNo: stream?.streamNo ?? null,
          mediaVideoId: streams.mediaVideoId ?? "",
          expectedSize: stream?.fileSize ?? null,
          subtitleVtt: subtitleTextRef.current,
        });
        toast.success("已加入下载", {
          description: `${angle.name} · 可在右上角下载管理中查看进度`,
        });
      } catch (err) {
        toast.danger("下载失败", { description: String(err) });
      }
    },
    [streams, title, course, semesterName, teacher, subtitleTextRef],
  );

  const confirmAndDownload = useCallback(
    async (streamName: string, streamNo: string | null) => {
      if (!streams.mediaVideoId) {
        toast.warning("该课次还没有可下载的录像");
        return;
      }
      try {
        const urls = await downloadUrls(streams.mediaVideoId);
        const target =
          urls.find((u) => u.streamNo === streamNo) ??
          urls.find((u) => u.streamName === streamName);
        if (!target) {
          toast.warning("未找到该画面的下载地址");
          return;
        }
        await startDownload({
          key: target.streamNo || target.streamName || streamName,
          name: streamName,
          playUrl: target.fileUrl,
        });
      } catch (err) {
        toast.danger("获取下载地址失败", { description: String(err) });
      }
    },
    [streams, startDownload],
  );

  return (
    <>
      <section aria-labelledby="patrol-download-heading" className="mt-8">
        <div className="flex items-center gap-2 mb-3">
          <h2 id="patrol-download-heading" className="text-lg font-medium flex items-center gap-2">
            <LuDownload className="text-primary" aria-hidden="true" />
            <span>下载录像</span>
          </h2>
        </div>
        {!streams.download && <div className="text-xs text-muted mb-2">平台未开放该课次的下载</div>}
        <div className="flex flex-col gap-2.5">
          {streams.streams.map((stream) => {
            // 任务匹配键：课次名 + 画面名
            const task = downloads.find(
              (d) => d.lessonName === (title ?? "") && d.streamName === stream.name,
            );
            const total = stream.fileSize ?? 0;
            const percent =
              task && total > 0
                ? Math.min(100, Math.max(0, Math.round((task.downloaded / total) * 100)))
                : 0;
            const busy = task
              ? task.status === "downloading" ||
                task.status === "preparing" ||
                task.status === "saving" ||
                task.status === "paused"
              : false;
            return (
              <Card key={stream.id} variant="outlined" className="p-3">
                <div className="flex items-center justify-between gap-3">
                  <div className="min-w-0">
                    <div className="text-sm font-medium text-foreground">{stream.name}</div>
                    <div className="text-xs text-muted">
                      {formatBytes(stream.fileSize)} · {formatDuration(stream.duration)}
                    </div>
                  </div>
                  <Button
                    variant="text"
                    disabled={!streams.download || busy}
                    onClick={() =>
                      setConfirmStream({
                        name: stream.name,
                        streamNo: stream.streamNo ?? null,
                      })
                    }
                    aria-label={`下载${stream.name}`}
                  >
                    <LuDownload aria-hidden="true" />
                    {task?.status === "completed"
                      ? "已完成"
                      : task?.status === "failed"
                        ? "重试"
                        : "下载"}
                  </Button>
                </div>
                {task &&
                  (task.status === "downloading" ||
                    task.status === "paused" ||
                    task.status === "preparing" ||
                    task.status === "saving") && (
                    <div className="mt-2 flex items-center gap-2">
                      <Progress
                        variant="linear"
                        value={percent}
                        max={100}
                        className="w-full"
                        aria-label={`${stream.name} 下载进度`}
                      />
                      <span className="text-xs text-muted whitespace-nowrap">
                        {percent}% · {formatBytes(task.downloaded)}/{formatBytes(task.total)}
                        {task.status === "downloading" && ` · ${formatBytes(task.speed)}/s`}
                      </span>
                    </div>
                  )}
                {task?.status === "failed" && task.error && (
                  <div className="text-xs text-danger mt-1 break-all">{task.error}</div>
                )}
              </Card>
            );
          })}
        </div>
      </section>
      {confirmStream &&
        createPortal(
          <Dialog
            open
            onClose={() => setConfirmStream(null)}
            headline="确认下载"
            size="small"
            actions={
              <>
                <Button variant="text" onClick={() => setConfirmStream(null)}>
                  取消
                </Button>
                <Button
                  variant="filled"
                  onClick={() => {
                    const target = confirmStream;
                    setConfirmStream(null);
                    void confirmAndDownload(target.name, target.streamNo);
                  }}
                >
                  开始下载
                </Button>
              </>
            }
          >
            <p>
              即将下载「{confirmStream.name}」录像{course ? `（${course}）` : ""}
              ，文件较大（
              {formatBytes(
                streams.streams.find((s) => s.name === confirmStream.name)?.fileSize ?? 0,
              )}
              ），将通过 aria2 后台下载到 {downloadDir ?? "应用保存目录"}，支持断点续传。
            </p>
          </Dialog>,
          document.body,
        )}
    </>
  );
}
