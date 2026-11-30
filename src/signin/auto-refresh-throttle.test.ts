import { beforeEach, describe, expect, it } from "vite-plus/test";
import {
  AUTO_FORCE_THROTTLE_MS,
  allowAutoForce,
  recordForce,
  resetAutoForceThrottle,
} from "./auto-refresh-throttle";

// 用足够大的时间基准：last 缺省为 0 时不会被当成「刚刚刷新过」。
const T0 = 1_000_000;

beforeEach(() => {
  resetAutoForceThrottle();
});

describe("auto-refresh-throttle", () => {
  it("suppresses auto force within the throttle window", () => {
    expect(allowAutoForce("lms", T0)).toBe(true);
    expect(allowAutoForce("lms", T0 + AUTO_FORCE_THROTTLE_MS - 1)).toBe(false);
    expect(allowAutoForce("lms", T0 + AUTO_FORCE_THROTTLE_MS)).toBe(true);
  });

  it("keys slots independently", () => {
    expect(allowAutoForce("lms", T0)).toBe(true);
    expect(allowAutoForce("szu", T0)).toBe(true);
  });

  it("manual force resets the throttle timestamp", () => {
    expect(allowAutoForce("lms", T0)).toBe(true);
    recordForce("lms", T0 + 1000);
    expect(allowAutoForce("lms", T0 + 1000 + AUTO_FORCE_THROTTLE_MS - 1)).toBe(false);
    expect(allowAutoForce("lms", T0 + 1000 + AUTO_FORCE_THROTTLE_MS)).toBe(true);
  });
});
