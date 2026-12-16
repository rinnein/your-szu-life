let pending: string | null = null;
const listeners = new Set<() => void>();

/** 未登录设备收到配对深链后暂存目标，等 AuthStep 就绪时自动拨入。 */
export function setPendingPairTarget(target: string) {
  pending = target;
  for (const listener of listeners) listener();
}

export function takePendingPairTarget(): string | null {
  const value = pending;
  pending = null;
  return value;
}

export function subscribePendingPairTarget(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
