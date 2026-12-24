/**
 * 签到/打卡页：畅课（LMS）与 SZU（实验性）两个签到渠道。
 *
 * 刷新收在顶栏动作区（进行中换成指示器并禁用），busy 由当前面板回报；
 * 楼栋列表读取失败不阻塞页面，下拉只剩默认项并给一行说明。
 */
import { useCallback, useState } from "react";
import * as tauriCore from "@tauri-apps/api/core";
import { Button, Card, LoadingIndicator } from "material/react";
import { LuMapPin, LuRefreshCw, LuTrash2 } from "react-icons/lu";
import { AdaptiveTabs, SettingList, SettingRow, toast } from "../ui";
import { useLogicalNavigation } from "../logical-navigation";
import { errorMessage, useAsyncLoad } from "../async-state";
import { usePending } from "../use-pending";
import { PageSurface } from "../shell/PageSurface";
import { TopAppBar } from "../shell/TopAppBar";
import { AuthGate } from "../shell/AuthGate";
import { LmsPanel } from "./LmsPanel";
import { SzuPanel } from "./SzuPanel";
import type { Building, SavedPoint } from "./types";

const TAB_ITEMS = [
  { value: "lms", label: "畅课" },
  { value: "szu", label: "SZU（实验性）" },
] as const;

export default function SignInPage({
  tab,
  course,
  start,
  open,
}: {
  tab: "lms" | "szu";
  course?: string;
  start?: number;
  open?: boolean;
}) {
  const navigation = useLogicalNavigation();
  const pending = usePending();

  const loadedBuildings = useAsyncLoad<Building[]>(() =>
    tauriCore.invoke<Building[]>("signin_get_buildings"),
  );
  const buildings = loadedBuildings.state.status === "ready" ? loadedBuildings.state.data : [];
  const buildingsFailed = loadedBuildings.state.status === "error";

  const loadedSavedPoints = useAsyncLoad<SavedPoint[]>(() =>
    tauriCore.invoke<SavedPoint[]>("signin_list_saved_points"),
  );
  const savedPoints =
    loadedSavedPoints.state.status === "ready" ? loadedSavedPoints.state.data : [];

  const handlePointSaved = useCallback(
    (point: SavedPoint) => {
      const current =
        loadedSavedPoints.state.status === "ready" ? loadedSavedPoints.state.data : [];
      loadedSavedPoints.apply([point, ...current.filter((item) => item.id !== point.id)]);
    },
    [loadedSavedPoints],
  );

  const handlePointDeleted = useCallback(
    (id: string) => {
      const current =
        loadedSavedPoints.state.status === "ready" ? loadedSavedPoints.state.data : [];
      loadedSavedPoints.apply(current.filter((item) => item.id !== id));
    },
    [loadedSavedPoints],
  );

  const deleteSavedPoint = async (point: SavedPoint) => {
    const outcome = await pending.run(`delete:${point.id}`, () =>
      tauriCore.invoke<boolean>("signin_delete_saved_point", { id: point.id }),
    );
    if (outcome.ok) {
      handlePointDeleted(point.id);
      toast.success(`已删除定位点「${point.name}」`);
    } else if (!outcome.skipped) {
      toast.danger("删除定位点失败", { description: errorMessage(outcome.error) });
    }
  };

  const [refresh, setRefresh] = useState<{ nonce: number; busy: boolean }>({
    nonce: 0,
    busy: false,
  });
  const requestRefresh = useCallback(
    () => setRefresh((r) => ({ nonce: r.nonce + 1, busy: true })),
    [],
  );
  const setBusy = useCallback(
    (busy: boolean) => setRefresh((r) => (r.busy === busy ? r : { ...r, busy })),
    [],
  );

  return (
    <AuthGate>
      <PageSurface maxWidth="md">
        <TopAppBar
          title="签到打卡"
          description="畅课与 SZU 考勤的数字、雷达、扫码与拍照签到"
          actions={
            <Button
              variant="text"
              disabled={refresh.busy}
              onClick={requestRefresh}
              aria-label="刷新签到信息"
            >
              {refresh.busy ? <LoadingIndicator size={16} /> : <LuRefreshCw aria-hidden="true" />}
              刷新
            </Button>
          }
        />

        <div className="grid gap-6">
          <AdaptiveTabs
            label="签到渠道"
            items={TAB_ITEMS}
            value={tab}
            onChange={(next) => void navigation.replace(`/study/signin?tab=${next}`)}
            ariaLabel="签到渠道"
          />

          {tab === "lms" ? (
            <LmsPanel
              buildings={buildings}
              buildingsFailed={buildingsFailed}
              savedPoints={savedPoints}
              onPointSaved={handlePointSaved}
              onPointDeleted={handlePointDeleted}
              initialCourse={course}
              open={open}
              refreshNonce={refresh.nonce}
              onBusyChange={setBusy}
            />
          ) : (
            <SzuPanel
              buildings={buildings}
              buildingsFailed={buildingsFailed}
              savedPoints={savedPoints}
              onPointSaved={handlePointSaved}
              onPointDeleted={handlePointDeleted}
              initialCourse={course}
              initialStart={start}
              open={open}
              refreshNonce={refresh.nonce}
              onBusyChange={setBusy}
            />
          )}

          {savedPoints.length > 0 && (
            <Card variant="outlined" data-testid="saved-points-card">
              <div slot="headline">已记录定位点</div>
              <div slot="subhead">
                手动 GPS 定位保存的坐标点（GCJ-02），可在雷达与 SZU 签到中直接选用或删除。
              </div>
              <SettingList>
                {savedPoints.map((point) => {
                  const deleting = pending.isPending(`delete:${point.id}`);
                  return (
                    <SettingRow
                      key={point.id}
                      icon={<LuMapPin aria-hidden="true" />}
                      title={point.name}
                      description={`${point.latitudeGcj02.toFixed(5)}, ${point.longitudeGcj02.toFixed(5)}`}
                    >
                      <Button
                        variant="text"
                        disabled={deleting}
                        aria-label={`删除已记录定位点 ${point.name}`}
                        onClick={() => void deleteSavedPoint(point)}
                      >
                        {deleting ? (
                          <LoadingIndicator size={16} />
                        ) : (
                          <LuTrash2 aria-hidden="true" />
                        )}
                        删除
                      </Button>
                    </SettingRow>
                  );
                })}
              </SettingList>
            </Card>
          )}
        </div>
      </PageSurface>
    </AuthGate>
  );
}
