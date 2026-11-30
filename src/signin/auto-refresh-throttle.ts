/**
 * 签到页自动强制刷新的限流。
 *
 * 挂载刷新与畅课 10s 定时刷新都经这里：距上次强制刷新不足
 * `AUTO_FORCE_THROTTLE_MS` 时退化为读缓存，避免快速进出页面时连刷。
 * 手动点「刷新」不受限，但会刷新时间戳，让随后的自动刷新不再叠加。
 *
 * 记录保存在模块级，面板卸载重挂后依然生效。
 */
export const AUTO_FORCE_THROTTLE_MS = 4000;

const lastForcedAt = new Map<string, number>();

export function allowAutoForce(slot: string, now = Date.now()): boolean {
  const last = lastForcedAt.get(slot) ?? 0;
  if (now - last < AUTO_FORCE_THROTTLE_MS) return false;
  lastForcedAt.set(slot, now);
  return true;
}

export function recordForce(slot: string, now = Date.now()): void {
  lastForcedAt.set(slot, now);
}

/** 仅测试用：清空所有通道的记录。 */
export function resetAutoForceThrottle(): void {
  lastForcedAt.clear();
}
