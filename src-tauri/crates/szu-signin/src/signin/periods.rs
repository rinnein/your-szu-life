//! 教务作息网格与「下课时刻」计算。
//!
//! 作息数据来自仓库根目录 `periods.json`，与前端 `src/timetable/periods.ts`
//! 共用同一份数据，避免前后端两处硬编码漂移。

use std::sync::OnceLock;

const EMBEDDED_JSON: &str =
    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../periods.json"));

#[derive(serde::Deserialize)]
struct PeriodRow {
    /// 该作息行覆盖的节次；大课间等空数组行不参与下课计算。
    periods: Vec<u32>,
    #[serde(rename = "endMinute")]
    end_minute: i64,
}

static ROWS: OnceLock<Vec<PeriodRow>> = OnceLock::new();

fn rows() -> &'static [PeriodRow] {
    ROWS.get_or_init(|| {
        serde_json::from_str::<Vec<PeriodRow>>(EMBEDDED_JSON).unwrap_or_else(|error| {
            log::error!("内置作息数据损坏: {error}");
            Vec::new()
        })
    })
}

/// 课次覆盖的教务节次结束时刻 + 课程自身结束（epoch 毫秒，去重升序）。
///
/// 节次结束时刻按 `start_ms` 所在本地日期换算；只有严格落在
/// `(start_ms, end_ms)` 内的节次结束才算「途中下课」，课程自身结束
/// 无论是否对齐网格都会追加一次。大课间行（`periods` 为空）被忽略。
pub fn dismissal_instants(start_ms: i64, end_ms: i64) -> Vec<i64> {
    use chrono::{NaiveTime, TimeZone};
    let Some(start) = chrono::Local.timestamp_millis_opt(start_ms).single() else {
        return vec![end_ms];
    };
    let date = start.date_naive();
    let mut points = Vec::new();
    for row in rows() {
        if row.periods.is_empty() {
            continue;
        }
        let Some(time) = NaiveTime::from_hms_opt(
            (row.end_minute / 60) as u32,
            (row.end_minute % 60) as u32,
            0,
        ) else {
            continue;
        };
        let Some(dt) = date.and_time(time).and_local_timezone(chrono::Local).single() else {
            continue;
        };
        let ms = dt.timestamp_millis();
        if ms > start_ms && ms < end_ms {
            points.push(ms);
        }
    }
    points.push(end_ms);
    points.sort_unstable();
    points.dedup();
    points
}

#[cfg(test)]
mod tests {
    use super::*;

    fn epoch(date: &str, hour: u32, minute: u32) -> i64 {
        use chrono::NaiveDate;
        let day = NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap();
        day.and_hms_opt(hour, minute, 0)
            .unwrap()
            .and_local_timezone(chrono::Local)
            .single()
            .unwrap()
            .timestamp_millis()
    }

    #[test]
    fn two_period_course_dismisses_at_each_period_end() {
        let start = epoch("2026-11-30", 8, 30);
        let end = epoch("2026-11-30", 9, 55);
        assert_eq!(
            dismissal_instants(start, end),
            vec![epoch("2026-11-30", 9, 10), epoch("2026-11-30", 9, 55)]
        );
    }

    #[test]
    fn end_off_grid_is_still_a_dismissal() {
        let start = epoch("2026-11-30", 8, 30);
        let end = epoch("2026-11-30", 10, 5);
        assert_eq!(
            dismissal_instants(start, end),
            vec![
                epoch("2026-11-30", 9, 10),
                epoch("2026-11-30", 9, 55),
                epoch("2026-11-30", 10, 5),
            ]
        );
    }

    #[test]
    fn merged_evening_block_uses_its_end() {
        let start = epoch("2026-11-30", 19, 0);
        let end = epoch("2026-11-30", 20, 20);
        assert_eq!(
            dismissal_instants(start, end),
            vec![epoch("2026-11-30", 20, 20)]
        );
    }
}
