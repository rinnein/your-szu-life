//! 课表驱动的计划探测。
//!
//! 探测节奏（按需求约定）：
//! - 开课时刻 ±3min 窗口：每 30s 一探；
//! - 每个「下课」时刻（教务作息网格里该课覆盖的节次结束 + 课程自身结束）
//!   ±3min 窗口：每 15s 一探，并强制刷新 LMS 列表（绕过其 30s 缓存）；
//! - 窗口之间（课中）：每 5min 一探，节拍夹到下一个窗口开启，避免整段跳窗；
//! - 无课时段：睡到下一个窗口，探测节拍随 activity 档位变化提前/放宽。
//!
//! [`next_probe`] 是纯函数，窗口计算可单测；[`run`] 是常驻循环，
//! 模式照抄 szu-oj 的 monitor（分块睡眠 + 档位变快提前 deadline）。

use std::sync::Arc;
use std::time::Duration;

use szu_core::activity::{self, ActivityTier};

use super::periods;
use super::Service;

/// 窗口半宽：关键时刻 ±3 分钟。
pub const WINDOW_HALF_MS: i64 = 3 * 60 * 1000;
/// 开课窗口内探测间隔。
const WINDOW_CADENCE_MS: i64 = 30 * 1000;
/// 下课窗口内探测间隔（比开课加密，且强制刷新 LMS）。
pub const END_WINDOW_CADENCE_MS: i64 = 15 * 1000;
/// 课中探测间隔。
const IN_COURSE_CADENCE_MS: i64 = 5 * 60 * 1000;
/// 开启自动签到后的课中探测间隔：点名可能在课中任意时刻发起，5 分钟会错过。
pub const AUTO_CHECKIN_CADENCE_MS: i64 = 60 * 1000;

/// 一次探测计划：何时醒、醒来后的节拍、是否处于下课窗口。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProbePlan {
    /// 下次探测时间（epoch 毫秒）。
    pub at_ms: i64,
    /// 醒来后到再下次探测的间隔。
    pub cadence_ms: i64,
    /// 是否处于下课窗口（需要强制刷新 LMS 列表）。
    pub dense: bool,
}

/// 依据课次（start/end 毫秒）与当前时间给出下一次探测计划。
/// 多节课取最早的计划；时间相同取更密的节拍。无课返回 None。
pub fn next_probe(sessions: &[(i64, i64)], now_ms: i64) -> Option<ProbePlan> {
    sessions
        .iter()
        .filter_map(|&(start_ms, end_ms)| session_next_probe(start_ms, end_ms, now_ms))
        .min_by_key(|plan| (plan.at_ms, plan.cadence_ms))
}

/// 当前是否处于探测窗口内（开课/下课窗口或课中）。
/// 首页 todos 的自动探测用它收敛节拍：窗外完全不动网络。
pub fn probe_window_active(sessions: &[(i64, i64)], now_ms: i64) -> bool {
    next_probe(sessions, now_ms).is_some_and(|plan| plan.at_ms <= now_ms)
}

/// 当前是否处于任一下课窗口内（需要强制刷新 LMS 列表）。
pub fn dismissal_window_active(sessions: &[(i64, i64)], now_ms: i64) -> bool {
    sessions.iter().any(|&(start_ms, end_ms)| {
        periods::dismissal_instants(start_ms, end_ms)
            .iter()
            .any(|&point| now_ms >= point - WINDOW_HALF_MS && now_ms <= point + WINDOW_HALF_MS)
    })
}

fn session_next_probe(start_ms: i64, end_ms: i64, now_ms: i64) -> Option<ProbePlan> {
    // 关键时刻：开课（30s）+ 各节次下课/课程结束（15s，强制刷新）。
    let mut points: Vec<(i64, bool)> = Vec::new();
    points.push((start_ms, false));
    for point in periods::dismissal_instants(start_ms, end_ms) {
        points.push((point, true));
    }
    points.sort_unstable_by_key(|&(at, _)| at);
    let first = points.first().map(|&(at, _)| at)?;
    let last = points.last().map(|&(at, _)| at).unwrap_or(first);

    // 1. 处于某个关键时刻的 ±3min 窗口内：立即探测，取更密的节拍（下课优先）。
    let mut matched: Option<ProbePlan> = None;
    for &(point, dense) in &points {
        if now_ms >= point - WINDOW_HALF_MS && now_ms <= point + WINDOW_HALF_MS {
            let plan = ProbePlan {
                at_ms: now_ms,
                cadence_ms: if dense {
                    END_WINDOW_CADENCE_MS
                } else {
                    WINDOW_CADENCE_MS
                },
                dense,
            };
            if matched.is_none_or(|existing| plan.cadence_ms < existing.cadence_ms) {
                matched = Some(plan);
            }
        }
    }
    if let Some(plan) = matched {
        return Some(plan);
    }

    // 2. 课中（已过开课窗口、未到最后一个下课窗口）：5min 节拍，
    //    但不越过下一个窗口开启，保证下课窗口总能进入加密节拍。
    if now_ms > first + WINDOW_HALF_MS && now_ms < last - WINDOW_HALF_MS {
        let next_open = points
            .iter()
            .map(|&(point, _)| point - WINDOW_HALF_MS)
            .filter(|&open| open > now_ms)
            .min()
            .unwrap_or(now_ms + IN_COURSE_CADENCE_MS);
        let cadence = IN_COURSE_CADENCE_MS.min((next_open - now_ms).max(1));
        return Some(ProbePlan {
            at_ms: now_ms,
            cadence_ms: cadence,
            dense: false,
        });
    }

    // 3. 早于第一个窗口：睡到窗口开启。
    if now_ms < first - WINDOW_HALF_MS {
        let dense = points[0].1;
        return Some(ProbePlan {
            at_ms: first - WINDOW_HALF_MS,
            cadence_ms: if dense {
                END_WINDOW_CADENCE_MS
            } else {
                WINDOW_CADENCE_MS
            },
            dense,
        });
    }

    // 4. 全部窗口已过。
    None
}

/// 自动签到开启时收紧探测节拍：下课窗口保持 15s，课中 5min 压到 60s。
pub fn effective_cadence(cadence_ms: i64, auto_checkin: bool) -> i64 {
    if auto_checkin {
        cadence_ms.min(AUTO_CHECKIN_CADENCE_MS)
    } else {
        cadence_ms
    }
}

/// 探测循环：每轮先算下次计划，分块睡到点再探测。
/// 档位变快（Active/Foreground）时把最长睡眠块压短，让探测尽快跟上。
pub async fn run(service: Arc<Service>) {
    let mut last_tier = activity::tier(Some("signin"));
    let mut last_auto = service.auto_checkin_active();
    let mut deadline: Option<ProbePlan> = None;
    loop {
        let tier = activity::tier(Some("signin"));
        if tier != last_tier {
            last_tier = tier;
            // 档位变快时立即重新计划并探测一次。
            if tier != ActivityTier::Background {
                deadline = None;
            }
        }
        let auto = service.auto_checkin_active();
        if auto != last_auto {
            last_auto = auto;
            // 用户刚打开自动签到：不要等完当前 5min 课中睡眠。
            if auto {
                deadline = None;
            }
        }
        let now = chrono::Utc::now().timestamp_millis();
        let sessions = service.today_sessions(now);
        let plan = deadline
            .filter(|plan| plan.at_ms > now)
            .or_else(|| next_probe(&sessions, now));
        match plan {
            Some(plan) if plan.at_ms <= now => {
                // 下课窗口强制刷新 LMS 列表，绕过其 30s 缓存。
                service.probe(plan.dense).await;
                // 房间生命周期跟随探测节拍：窗口内自动建房、窗外自动回收。
                service.update_rooms(now).await;
                let cadence = effective_cadence(plan.cadence_ms, auto);
                deadline = Some(ProbePlan {
                    at_ms: now + cadence,
                    cadence_ms: cadence,
                    dense: plan.dense,
                });
            }
            Some(plan) => {
                let remaining = (plan.at_ms - now).max(100) as u64;
                let chunk = if tier == ActivityTier::Background {
                    60_000
                } else {
                    15_000
                };
                tokio::time::sleep(Duration::from_millis(remaining.min(chunk))).await;
            }
            None => {
                // 无探测窗口：房间可能仍在 ±10min 房间窗内，先维护一次
                // （无网络，纯本地状态转移），再低频兜底轮询。
                service.update_rooms(now).await;
                let idle = activity::interval(
                    Some("signin"),
                    Duration::from_secs(120),
                    Duration::from_secs(600),
                    Duration::from_secs(1800),
                );
                let chunk = if tier == ActivityTier::Background { 60_000 } else { 30_000 };
                tokio::time::sleep(activity::sleep_chunk(idle, Duration::from_millis(chunk))).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60 * 1000;

    /// 2026-11-30 的本地时刻（与 periods.json 的作息同一时区）。
    fn at(hour: u32, minute: u32) -> i64 {
        use chrono::NaiveDate;
        let day = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        day.and_hms_opt(hour, minute, 0)
            .unwrap()
            .and_local_timezone(chrono::Local)
            .single()
            .unwrap()
            .timestamp_millis()
    }

    fn plan_at(sessions: &[(i64, i64)], now: i64) -> Option<ProbePlan> {
        next_probe(sessions, now)
    }

    #[test]
    fn start_window_is_30s_and_not_dense() {
        let start = at(8, 30);
        let end = at(9, 55);
        let sessions = [(start, end)];
        // 开课前 10 分钟：计划在 start-3min。
        let plan = plan_at(&sessions, start - 10 * MIN).unwrap();
        assert_eq!(plan.at_ms, start - WINDOW_HALF_MS);
        assert_eq!(plan.cadence_ms, WINDOW_CADENCE_MS);
        assert!(!plan.dense);
        // 开课窗口内：立即探测，30s，非下课。
        let plan = plan_at(&sessions, start).unwrap();
        assert_eq!(plan.at_ms, start);
        assert_eq!(plan.cadence_ms, WINDOW_CADENCE_MS);
        assert!(!plan.dense);
    }

    #[test]
    fn dismissal_windows_are_15s_and_dense() {
        let start = at(8, 30);
        let end = at(9, 55);
        let sessions = [(start, end)];
        // 第 1 节下课 9:10 与课程结束 9:55 都加密。
        let plan = plan_at(&sessions, at(9, 10)).unwrap();
        assert_eq!(plan.cadence_ms, END_WINDOW_CADENCE_MS);
        assert!(plan.dense);
        let plan = plan_at(&sessions, at(9, 55)).unwrap();
        assert_eq!(plan.cadence_ms, END_WINDOW_CADENCE_MS);
        assert!(plan.dense);
        assert!(dismissal_window_active(&sessions, at(9, 10)));
        assert!(dismissal_window_active(&sessions, at(9, 55)));
        assert!(!dismissal_window_active(&sessions, at(8, 40)));
    }

    #[test]
    fn in_course_cadence_clamps_to_next_window() {
        let start = at(8, 30);
        let end = at(9, 55);
        let sessions = [(start, end)];
        // 9:05 距第 1 节下课窗口 9:07 只剩 2 分钟：课中节拍夹到 2min。
        let plan = plan_at(&sessions, at(9, 5)).unwrap();
        assert_eq!(plan.at_ms, at(9, 5));
        assert_eq!(plan.cadence_ms, 2 * MIN);
        assert!(!plan.dense);
    }

    #[test]
    fn no_plan_after_last_window() {
        let start = at(8, 30);
        let end = at(9, 55);
        let sessions = [(start, end)];
        assert!(plan_at(&sessions, end + 10 * MIN).is_none());
        assert!(plan_at(&[], start).is_none());
    }

    #[test]
    fn back_to_back_prefers_dense_cadence() {
        // 上一节 9:55 下课，下一节 9:55 上课：窗口重叠时取更密的 15s。
        let a = (at(8, 30), at(9, 55));
        let b = (at(9, 55), at(11, 20));
        let plan = plan_at(&[a, b], at(9, 55)).unwrap();
        assert_eq!(plan.cadence_ms, END_WINDOW_CADENCE_MS);
        assert!(plan.dense);
    }

    #[test]
    fn midpoint_is_no_longer_a_dense_window() {
        // 单节课 13:30–14:10，中点 13:50 不是网格下课点：课中 5min、非下课。
        let start = at(13, 30);
        let end = at(14, 10);
        let plan = plan_at(&[(start, end)], at(13, 50)).unwrap();
        assert_eq!(plan.cadence_ms, IN_COURSE_CADENCE_MS);
        assert!(!plan.dense);
    }

    #[test]
    fn auto_checkin_tightens_only_long_cadences() {
        assert_eq!(
            effective_cadence(END_WINDOW_CADENCE_MS, true),
            END_WINDOW_CADENCE_MS
        );
        assert_eq!(
            effective_cadence(IN_COURSE_CADENCE_MS, true),
            AUTO_CHECKIN_CADENCE_MS
        );
        assert_eq!(
            effective_cadence(IN_COURSE_CADENCE_MS, false),
            IN_COURSE_CADENCE_MS
        );
    }
}
