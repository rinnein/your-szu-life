import * as tauriCore from "@tauri-apps/api/core";
import type { LocationOutcome } from "./types";

export interface LocatedReading {
  latitude: number;
  longitude: number;
  isWgs84: boolean;
  accuracyM?: number | null;
  provider: string;
}

const BROWSER_GEO_TIMEOUT_MS = 15_000;

function browserGeolocationErrorMessage(error: GeolocationPositionError): string {
  switch (error.code) {
    case 1:
      return "定位权限被拒绝，请在系统设置中允许定位权限";
    case 2:
      return "当前无法获取位置信息，请检查设备定位服务";
    case 3:
      return "定位超时，请移至信号较好的位置重试";
    default:
      return error.message || "定位失败";
  }
}

/**
 * 获取当前设备定位：优先调用后端原生 GPS（Android `LocationManager`），
 * 不支持原生桥接的平台回退浏览器 Geolocation API。
 */
export async function locateCurrentPosition(): Promise<LocatedReading> {
  const native = await tauriCore.invoke<LocationOutcome>("signin_get_current_location");
  if (native.status === "ok") {
    return {
      latitude: native.latitude,
      longitude: native.longitude,
      isWgs84: native.isWgs84,
      accuracyM: native.accuracyM,
      provider: native.provider,
    };
  }
  if (
    !("geolocation" in navigator) ||
    typeof navigator.geolocation?.getCurrentPosition !== "function"
  ) {
    throw new Error("当前设备不支持定位功能");
  }
  return new Promise<LocatedReading>((resolve, reject) => {
    navigator.geolocation.getCurrentPosition(
      (position) => {
        resolve({
          latitude: position.coords.latitude,
          longitude: position.coords.longitude,
          isWgs84: true,
          accuracyM: Number.isFinite(position.coords.accuracy)
            ? position.coords.accuracy
            : undefined,
          provider: "browser",
        });
      },
      (error) => reject(new Error(browserGeolocationErrorMessage(error))),
      { enableHighAccuracy: true, timeout: BROWSER_GEO_TIMEOUT_MS, maximumAge: 0 },
    );
  });
}

const PROVIDER_LABEL: Record<string, string> = {
  gps: "GPS 定位",
  fused: "融合定位",
  network: "网络定位",
  browser: "系统定位",
};

export function formatLocationNote(reading: LocatedReading): string {
  const provider = PROVIDER_LABEL[reading.provider] ?? "定位";
  if (reading.accuracyM != null && Number.isFinite(reading.accuracyM)) {
    return `${provider} · 精度约 ${Math.round(reading.accuracyM)}m`;
  }
  return provider;
}
