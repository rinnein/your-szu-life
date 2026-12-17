use super::{
    ehall::Ehall,
    model::{ExamItem, ExamReport, ExamTerm, UnscheduledExam},
    protocol::{self, Error, Failure, Result},
};
use chrono::{FixedOffset, NaiveDateTime, TimeZone};
use serde_json::{json, Value};

const WDKSAP_ENTRY: &str = "https://ehall.szu.edu.cn/jwapp/sys/wdksapMobile/*default/index.do";
const WDKSAP_MODULE: &str = "/jwapp/sys/wdksapMobile/modules/ksap";

pub(super) struct Exams {
    ehall: Ehall,
}

impl Exams {
    pub fn from_app(app: &tauri::AppHandle) -> Result<Self> {
        Ok(Self {
            ehall: Ehall::from_app(app)?,
        })
    }

    pub fn load(&self, student: &str, preferred_term: Option<&str>) -> Result<ExamReport> {
        self.ehall.bootstrap_entry(WDKSAP_ENTRY)?;
        self.initialize_app()?;
        self.load_bootstrapped(student, preferred_term)
    }

    /// 移动端微应用在进入模块 API 前必须先调用 getAppConfig 建立角色会话。
    fn initialize_app(&self) -> Result<()> {
        let value = self.ehall.post(
            "/jwapp/sys/mobilepub/getAppConfig/wdksapMobile.do",
            &[],
            WDKSAP_ENTRY,
        )?;
        let code = protocol::text(&value["code"]);
        if code != "0" && code != "200" && !code.is_empty() {
            return Err(Error::new(
                Failure::Session,
                "考试安排应用初始化失败，请重新登录应用后再试",
            ));
        }
        Ok(())
    }

    fn load_bootstrapped(&self, student: &str, preferred_term: Option<&str>) -> Result<ExamReport> {
        self.ensure_visible()?;
        let terms = self.terms()?;
        let selected = select_term(&terms, preferred_term).ok_or_else(|| {
            Error::new(
                Failure::Protocol,
                "教务系统没有返回考试学期信息，请稍后重试",
            )
        })?;
        let term_name = terms
            .iter()
            .find(|term| term.id == selected)
            .map(|term| term.name.clone())
            .unwrap_or_else(|| selected.clone());
        let items = self.scheduled(&selected)?;
        let unscheduled = self.unscheduled(student, &selected, &items);
        Ok(ExamReport {
            term_id: selected,
            term_name,
            terms,
            items,
            unscheduled,
            updated_at: chrono::Utc::now().timestamp_millis(),
        })
    }

    fn ensure_visible(&self) -> Result<()> {
        let value = self.ehall.post(
            &format!("{WDKSAP_MODULE}/cxxtcs.do"),
            &[
                ("CSDM".into(), "KW".into()),
                ("ZCSDM".into(), "XSCK".into()),
            ],
            WDKSAP_ENTRY,
        )?;
        let visible = value["datas"]["cxxtcs"]["rows"]
            .as_array()
            .and_then(|rows| rows.first())
            .map(|row| protocol::text(&row["CSZA"]))
            .unwrap_or_default();
        if visible == "1" {
            Ok(())
        } else {
            Err(Error::new(Failure::Permanent, "当前账号不允许查看考试安排"))
        }
    }

    fn terms(&self) -> Result<Vec<ExamTerm>> {
        let value = self.ehall.get(
            &format!("{WDKSAP_MODULE}/cxkspc.do?*order=-XNXQDM&pageSize=999&pageNumber=1"),
            WDKSAP_ENTRY,
        )?;
        let rows = value["datas"]["cxkspc"]["rows"]
            .as_array()
            .ok_or_else(|| Error::new(Failure::Protocol, "考试学期接口格式变化，请稍后重试"))?;
        let mut terms: Vec<ExamTerm> = Vec::new();
        for row in rows {
            let id = protocol::text(&row["XNXQDM"]).trim().to_string();
            if id.is_empty() || terms.iter().any(|term| term.id == id) {
                continue;
            }
            let name = protocol::text(&row["XNXQDM_DISPLAY"]).trim().to_string();
            terms.push(ExamTerm {
                id: id.clone(),
                name: if name.is_empty() { id } else { name },
            });
        }
        Ok(terms)
    }

    fn scheduled(&self, term: &str) -> Result<Vec<ExamItem>> {
        let value = self.ehall.post(
            &format!("{WDKSAP_MODULE}/wdksap.do"),
            &[
                ("XNXQDM".into(), term.to_string()),
                ("*order".into(), "+KSSJMS".into()),
            ],
            WDKSAP_ENTRY,
        )?;
        let rows = value["datas"]["wdksap"]["rows"]
            .as_array()
            .ok_or_else(|| Error::new(Failure::Protocol, "考试安排接口格式变化，请稍后重试"))?;
        Ok(normalize_scheduled(rows, term))
    }

    fn unscheduled(&self, student: &str, term: &str, items: &[ExamItem]) -> Vec<UnscheduledExam> {
        let codes: Vec<&str> = items
            .iter()
            .map(|item| item.course_code.as_str())
            .filter(|code| !code.is_empty())
            .collect();
        let mut filters = Vec::new();
        if !codes.is_empty() {
            filters.push(json!({
                "name": "KCH",
                "linkopt": "AND",
                "builder": "m_value_not_equal",
                "value": codes.join(",")
            }));
        }
        filters.push(json!({
            "name": "XH",
            "linkopt": "AND",
            "builder": "equal",
            "value": student
        }));
        filters.push(json!({
            "name": "XNXQDM",
            "linkopt": "AND",
            "builder": "equal",
            "value": term
        }));
        let Some(query) = serde_json::to_string(&Value::Array(filters)).ok() else {
            return Vec::new();
        };
        let Ok(value) = self.ehall.post(
            &format!("{WDKSAP_MODULE}/wapks.do"),
            &[("querySetting".into(), query)],
            WDKSAP_ENTRY,
        ) else {
            return Vec::new();
        };
        let Some(rows) = value["datas"]["wapks"]["rows"].as_array() else {
            return Vec::new();
        };
        let mut result: Vec<UnscheduledExam> = rows
            .iter()
            .filter_map(|row| {
                let course_name = protocol::text(&row["KCM"]).trim().to_string();
                if course_name.is_empty() {
                    return None;
                }
                Some(UnscheduledExam {
                    course_code: protocol::text(&row["KCH"]).trim().to_string(),
                    course_name,
                    teacher: protocol::text(&row["ZJJS"]).trim().to_string(),
                    section: protocol::text(&row["KXH"]).trim().to_string(),
                    credits: number(&row["XF"]),
                })
            })
            .collect();
        result.sort_by(|a, b| {
            a.course_code
                .cmp(&b.course_code)
                .then(a.section.cmp(&b.section))
                .then(a.course_name.cmp(&b.course_name))
        });
        result
    }
}

fn select_term(terms: &[ExamTerm], preferred: Option<&str>) -> Option<String> {
    if let Some(preferred) = preferred.map(str::trim).filter(|term| !term.is_empty()) {
        return Some(preferred.to_string());
    }
    terms.first().map(|term| term.id.clone())
}

fn normalize_scheduled(rows: &[Value], term: &str) -> Vec<ExamItem> {
    let mut items: Vec<ExamItem> = rows
        .iter()
        .filter_map(|row| {
            let course_name = protocol::text(&row["KCM"]).trim().to_string();
            let exam_name = protocol::text(&row["KSMC"]).trim().to_string();
            if course_name.is_empty() && exam_name.is_empty() {
                return None;
            }
            let date = protocol::text(&row["KSRQ"]).trim().to_string();
            let start_time = protocol::text(&row["KSSJ"]).trim().to_string();
            let end_time = protocol::text(&row["JSSJ"]).trim().to_string();
            let start_at = parse_exam_datetime(&date, &start_time);
            let end_at = parse_exam_datetime(&date, &end_time)
                .map(|end| match start_at {
                    Some(start) if end < start => end + 24 * 60 * 60 * 1000,
                    _ => end,
                })
                .or(start_at);
            let course_code = protocol::text(&row["KCH"]).trim().to_string();
            let section = protocol::text(&row["KXH"]).trim().to_string();
            let exam_setting = protocol::text(&row["KSDM"]).trim().to_string();
            let exam_no = protocol::text(&row["KSXH"]).trim().to_string();
            let wid = protocol::text(&row["WID"]).trim().to_string();
            let id = if !exam_setting.is_empty() || !section.is_empty() || !exam_no.is_empty() {
                format!("{term}:{exam_setting}:{section}:{exam_no}:{course_code}")
            } else if !wid.is_empty() {
                wid
            } else {
                format!("{term}:{course_code}:{section}:{}", start_at.unwrap_or(0))
            };
            let display_time = {
                let display = protocol::text(&row["KSSJMS"]).trim().to_string();
                if display.is_empty() {
                    match (date.as_str(), start_time.as_str(), end_time.as_str()) {
                        (date, start, end) if !date.is_empty() && !start.is_empty() => {
                            if end.is_empty() {
                                format!("{date} {start}")
                            } else {
                                format!("{date} {start}-{end}")
                            }
                        }
                        _ => String::new(),
                    }
                } else {
                    display
                }
            };
            Some(ExamItem {
                id,
                term_id: term.to_string(),
                course_code,
                course_name,
                exam_name,
                date,
                start_time,
                end_time,
                display_time,
                start_at,
                end_at,
                location: protocol::text(&row["JASMC"]).trim().to_string(),
                room_code: protocol::text(&row["JASDM"]).trim().to_string(),
                seat_no: protocol::text(&row["ZWH"]).trim().to_string(),
                exam_no,
                teacher: protocol::text(&row["ZJJS"]).trim().to_string(),
                college: protocol::text(&row["KKDWDM_DISPLAY"]).trim().to_string(),
                credits: number(&row["XF"]),
                arrange_mode: protocol::text(&row["PKFS"]).trim().to_string(),
            })
        })
        .collect();
    items.sort_by(|a, b| {
        a.start_at
            .is_none()
            .cmp(&b.start_at.is_none())
            .then_with(|| a.start_at.cmp(&b.start_at))
            .then_with(|| a.date.cmp(&b.date))
            .then_with(|| a.start_time.cmp(&b.start_time))
            .then_with(|| a.course_name.cmp(&b.course_name))
            .then_with(|| a.id.cmp(&b.id))
    });
    items
}

/// 考试时间按北京时间（UTC+8）录入，避免设备时区不同导致时间偏移。
fn parse_exam_datetime(date: &str, time: &str) -> Option<i64> {
    let date = date.trim();
    let time = time.trim().replace('：', ":");
    if date.is_empty() || time.is_empty() {
        return None;
    }
    let offset = FixedOffset::east_opt(8 * 3600)?;
    let candidates = [format!("{date} {time}"), format!("{date} {time}:00")];
    for candidate in candidates {
        for format in ["%Y-%m-%d %H:%M", "%Y-%m-%d %H:%M:%S"] {
            if let Ok(naive) = NaiveDateTime::parse_from_str(&candidate, format) {
                return offset
                    .from_local_datetime(&naive)
                    .single()
                    .map(|value| value.timestamp_millis());
            }
        }
    }
    None
}

fn number(value: &Value) -> Option<f64> {
    if let Some(number) = value.as_f64() {
        return Some(number);
    }
    let text = value.as_str()?.trim();
    if text.is_empty() {
        return None;
    }
    text.parse::<f64>().ok()
}

#[cfg(test)]
mod tests {
    use super::{normalize_scheduled, parse_exam_datetime, select_term};
    use crate::enrollment::model::ExamTerm;
    use serde_json::json;

    #[test]
    fn parses_beijing_time_to_utc_millis() {
        assert_eq!(
            parse_exam_datetime("2027-01-04", "14:00"),
            Some(1_799_042_400_000)
        );
        assert_eq!(
            parse_exam_datetime("2027-01-04", "14:00:00"),
            Some(1_799_042_400_000)
        );
        assert_eq!(parse_exam_datetime("", "14:00"), None);
        assert_eq!(parse_exam_datetime("2027-01-04", ""), None);
    }

    #[test]
    fn normalizes_rows_and_sorts_by_start() {
        let rows = vec![
            json!({
                "KCM": "概率论与数理统计",
                "KSMC": "期末考试",
                "KCH": "1900410001",
                "KXH": "13",
                "KSXH": "13",
                "KSDM": "3049",
                "KSRQ": "2027-01-05",
                "KSSJ": "19:00",
                "JSSJ": "21:00",
                "KSSJMS": "2027年01月05日(星期二)19:00-21:00",
                "JASMC": "汇文楼H3-404",
                "ZWH": "22",
                "ZJJS": "教师甲",
                "KKDWDM_DISPLAY": "数学科学学院",
                "XF": 3,
                "PKFS": "统一安排时间地点"
            }),
            json!({
                "KCM": "毛泽东思想和中国特色社会主义理论体系概论",
                "KSMC": "期末考试（社科）",
                "KCH": "5001990012",
                "KXH": "33",
                "KSXH": "33",
                "KSDM": "007ecf",
                "KSRQ": "2027-01-04",
                "KSSJ": "14:00",
                "JSSJ": "15:30",
                "KSSJMS": "2027年01月04日(星期一)14:00-15:30",
                "JASMC": "汇文楼H3-404",
                "ZWH": "27",
                "ZJJS": "教师乙",
                "KKDWDM_DISPLAY": "马克思主义学院",
                "XF": "3.0"
            }),
            json!({"KCM": "", "KSMC": ""}),
        ];
        let items = normalize_scheduled(&rows, "2026-2027-1");
        assert_eq!(items.len(), 2);
        assert_eq!(
            items[0].course_name,
            "毛泽东思想和中国特色社会主义理论体系概论"
        );
        assert_eq!(items[0].id, "2026-2027-1:007ecf:33:33:5001990012");
        assert_eq!(items[0].start_time, "14:00");
        assert_eq!(items[0].end_time, "15:30");
        assert!(items[0].start_at.is_some());
        assert!(items[0].end_at.is_some());
        assert_eq!(items[0].credits, Some(3.0));
        assert_eq!(items[1].course_code, "1900410001");
        assert_eq!(items[1].location, "汇文楼H3-404");
        assert_eq!(items[1].seat_no, "22");
    }

    #[test]
    fn end_time_fallback_and_missing_fields_are_tolerated() {
        let rows = vec![
            json!({"KCM": "无时间课程", "KCH": "A", "WID": "wid-1"}),
            json!({
                "KCM": "只给开始",
                "KCH": "B",
                "KSRQ": "2027-01-06",
                "KSSJ": "09:00"
            }),
            json!({
                "KCM": "跨日兜底",
                "KCH": "C",
                "KSRQ": "2027-01-07",
                "KSSJ": "23:30",
                "JSSJ": "01:00"
            }),
        ];
        let items = normalize_scheduled(&rows, "2026-2027-1");
        assert_eq!(items.len(), 3);
        let untimed = items
            .iter()
            .find(|item| item.course_name == "无时间课程")
            .unwrap();
        assert_eq!(untimed.id, "wid-1");
        assert_eq!(untimed.start_at, None);
        assert_eq!(untimed.end_at, None);
        assert_eq!(untimed.display_time, "");
        let start_only = items
            .iter()
            .find(|item| item.course_name == "只给开始")
            .unwrap();
        assert_eq!(start_only.end_at, start_only.start_at);
        assert_eq!(start_only.display_time, "2027-01-06 09:00");
        let crossing = items
            .iter()
            .find(|item| item.course_name == "跨日兜底")
            .unwrap();
        assert_eq!(
            crossing.end_at.unwrap() - crossing.start_at.unwrap(),
            90 * 60 * 1000
        );
    }

    #[test]
    fn preferred_term_overrides_latest() {
        let terms = vec![
            ExamTerm {
                id: "2026-2027-1".into(),
                name: "第一学期".into(),
            },
            ExamTerm {
                id: "2025-2026-2".into(),
                name: "第二学期".into(),
            },
        ];
        assert_eq!(select_term(&terms, None).as_deref(), Some("2026-2027-1"));
        assert_eq!(
            select_term(&terms, Some("2025-2026-2")).as_deref(),
            Some("2025-2026-2")
        );
        assert_eq!(
            select_term(&terms, Some("  ")).as_deref(),
            Some("2026-2027-1")
        );
        assert_eq!(
            select_term(&[], Some("2024-2025-1")).as_deref(),
            Some("2024-2025-1")
        );
        assert_eq!(select_term(&[], None), None);
    }
}
