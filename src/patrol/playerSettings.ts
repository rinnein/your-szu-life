/** 播放器设置持久化：默认静音与倍速。 */
export interface PlayerSettings {
  muted: boolean;
  rate: number;
}

const PLAYER_SETTINGS_KEY = "jxxk-player-settings";

export function loadPlayerSettings(): PlayerSettings {
  try {
    const raw = localStorage.getItem(PLAYER_SETTINGS_KEY);
    if (raw) {
      const parsed = JSON.parse(raw) as Partial<PlayerSettings>;
      return {
        muted: parsed.muted === true,
        rate: typeof parsed.rate === "number" && parsed.rate > 0 ? parsed.rate : 1,
      };
    }
  } catch {
    // 忽略
  }
  return { muted: false, rate: 1 };
}

export function savePlayerSettings(settings: PlayerSettings): void {
  try {
    localStorage.setItem(PLAYER_SETTINGS_KEY, JSON.stringify(settings));
  } catch {
    // 忽略
  }
}
