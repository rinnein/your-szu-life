use super::{
    ehall::Ehall,
    protocol::{self, Error, Failure, Result},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrainingPlan {
    /// 培养方案的显示名称。
    pub name: String,
    /// 培养方案要求的总学分。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_credits: Option<f64>,
    /// 方案课组及其课程要求。
    pub modules: Vec<TrainingModule>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrainingModule {
    /// eHall 课组代码。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// eHall 父课组代码；没有父课组时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_code: Option<String>,
    /// 课组名称。
    pub name: String,
    /// 课组要求学分。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_credits: Option<f64>,
    /// 课组包含的课程。
    pub courses: Vec<TrainingCourse>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrainingCourse {
    /// 学校课程号。
    pub code: String,
    /// 课程名称。
    pub name: String,
    /// 课程学分。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credits: Option<f64>,
    /// 学校返回的课程性质。
    pub nature: String,
}

pub struct Academic {
    ehall: Ehall,
}
/// eHall「我的课表」微应用。
const WDKB_ENTRY: &str = "https://ehall.szu.edu.cn/jwapp/sys/wdkb/*default/index.do";
const WDKB_APP_ID: &str = "4770397878132218";
/// eHall「学业完成查询」微应用（appId 来自 `serviceCenterData.json`）。
const XYWCX_ENTRY: &str = "https://ehall.szu.edu.cn/jwapp/sys/xywccx/*default/index.do";
const XYWCX_APP_ID: &str = "4980269146247992";

impl Academic {
    /// 用 authserver 的统一认证 SSO 自动建立 eHall 会话。
    pub fn from_app(app: &tauri::AppHandle) -> Result<Self> {
        Ok(Self {
            ehall: Ehall::from_app(app)?,
        })
    }

    /// 学业方案上下文（学号 + 培养方案 + 年级 + 学生类别）。
    ///
    /// 直接读 `cxscfa` 当前方案行：`cxxsscfa`（方案列表）在新版 eHall 会返回
    /// 403，且手动认证窗口捕获的那份上下文可能已随重算变化，不再使用。
    fn context(&self, student: &str) -> Result<Value> {
        let value = self.post("cxscfa", &[("XH".into(), student.into())])?;
        rows(&value, "cxscfa")?
            .first()
            .cloned()
            .ok_or_else(|| Error::new(Failure::Protocol, "当前账号还没有可用的学业完成方案"))
    }
    pub fn post(&self, name: &str, form: &[(String, String)]) -> Result<Value> {
        self.ehall.post(
            &format!("/jwapp/sys/xywccx/modules/xywccx/{name}.do"),
            form,
            XYWCX_ENTRY,
        )
    }

    /// 上课期间的学期固定课表（eHall `wdkb/xskcb`）。
    ///
    /// 与 sleepy 的 SZU 导入一致：先 GET `wdkb` 入口初始化微应用会话，
    /// 再 POST `dqxnxq.do` 取当前学期，最后 POST `xskcb.do`。
    pub fn semester_schedule(
        &self,
        preferred_term: Option<&str>,
    ) -> Result<super::model::SemesterSchedule> {
        self.ehall.bootstrap(WDKB_ENTRY, WDKB_APP_ID, "我的课表")?;

        let term_list =
            self.ehall
                .post("/jwapp/sys/wdkb/modules/jshkcb/dqxnxq.do", &[], WDKB_ENTRY)?;
        let rows = term_list["datas"]["dqxnxq"]["rows"]
            .as_array()
            .ok_or_else(|| Error::new(Failure::Protocol, "教务学期列表格式变化，请稍后重试"))?;
        let term = select_term(rows, preferred_term)?;

        let value = self.ehall.post(
            "/jwapp/sys/wdkb/modules/xskcb/xskcb.do",
            &[("XNXQDM".into(), term.clone())],
            WDKB_ENTRY,
        )?;
        let rows = value["datas"]["xskcb"]["rows"]
            .as_array()
            .ok_or_else(|| Error::new(Failure::Protocol, "教务课表格式变化，请稍后重试"))?;
        let mut courses = Vec::new();
        for row in rows {
            let name = protocol::text(&row["KCM"]).trim().to_string();
            let weekday = protocol::text(&row["SKXQ"]).parse::<u8>().unwrap_or(0);
            let start_period = protocol::text(&row["KSJC"]).parse::<u8>().unwrap_or(0);
            let end_period = protocol::text(&row["JSJC"]).parse::<u8>().unwrap_or(0);
            let clock = course_clock(&protocol::text(&row["KSSJ"]), &protocol::text(&row["JSSJ"]));
            if name.is_empty()
                || !(1..=7).contains(&weekday)
                || (clock.is_none() && (start_period == 0 || end_period < start_period))
            {
                continue;
            }
            let raw_weeks = protocol::text(&row["ZCMC"]).trim().to_string();
            let weeks = parse_weeks(&protocol::text(&row["SKZC"]), &raw_weeks);
            if weeks.is_empty() {
                continue;
            }
            courses.push(super::model::SemesterCourse {
                name,
                teacher: protocol::text(&row["SKJS"]).trim().to_string(),
                classroom: protocol::text(&row["JASMC"]).trim().to_string(),
                weekday,
                start_period,
                end_period,
                clock,
                weeks,
                raw_weeks,
            });
        }
        Ok(super::model::SemesterSchedule { term, courses })
    }
    pub fn load(&self, student: &str) -> Result<Value> {
        self.ehall
            .bootstrap(XYWCX_ENTRY, XYWCX_APP_ID, "学业完成查询")?;
        let row = self.context(student)?;
        if protocol::text(&row["XH"]) != student {
            return Err(Error::new(Failure::Permanent, "学业查询账户不匹配"));
        }
        let form: Vec<_> = ["XH", "PYFADM", "BYNJDM", "SCLBDM"]
            .iter()
            .map(|k| (k.to_string(), protocol::text(&row[*k])))
            .collect();
        let summary = self.post("cxscfa", &form)?;
        let modules = self.post("cxscfakz", &form)?;
        let mut output = vec![];
        for module in rows(&modules, "cxscfakz")? {
            let mut course_form = form.clone();
            for k in ["BY1", "KZH"] {
                course_form.push((k.into(), protocol::text(&module[k])));
            }
            course_form.extend([
                ("ISHIDE".into(), "0".into()),
                ("pageSize".into(), "100".into()),
                ("*order".into(), "+KCLBDM,+KCH".into()),
            ]);
            let mut courses = vec![];
            for page in 1..=100 {
                let mut f = course_form.clone();
                f.push(("pageNumber".into(), page.to_string()));
                let v = self.post("cxscfakzkc", &f)?;
                let r = rows(&v, "cxscfakzkc")?;
                courses.extend(r.clone());
                if r.len() < 100 {
                    break;
                }
                if page == 100 {
                    return Err(Error::new(Failure::Protocol, "学业课程分页超出上限"));
                }
            }
            output.push(json!({"module":module,"courses":courses}));
        }
        Ok(
            json!({"summary":rows(&summary,"cxscfa")?,"modules":output,"calculatedAt":row["CZSJ"],"updatedAt":chrono::Utc::now().timestamp_millis()}),
        )
    }
    pub fn recalculate(&self, student: &str) -> Result<Value> {
        self.ehall
            .bootstrap(XYWCX_ENTRY, XYWCX_APP_ID, "学业完成查询")?;
        let row = self.context(student)?;
        if protocol::text(&row["XH"]) != student {
            return Err(Error::new(Failure::Permanent, "学业账户不匹配"));
        }
        let form: Vec<_> = ["PYFADM", "BYNJDM", "SCLBDM"]
            .iter()
            .map(|k| (k.to_string(), protocol::text(&row[*k])))
            .collect();
        if form.iter().any(|(_, v)| v.is_empty()) {
            return Err(Error::new(Failure::Protocol, "学业方案参数缺失"));
        }
        let result = self.post("bysc", &form)?;
        if protocol::text(&result["datas"]["bysc"]["code"]) != "0" {
            return Err(Error::new(Failure::Business, "学校未确认重算请求"));
        }
        Ok(result)
    }
    pub fn progress(&self, student: &str) -> Result<Value> {
        self.ehall
            .bootstrap(XYWCX_ENTRY, XYWCX_APP_ID, "学业完成查询")?;
        self.post("byscjd", &[("ZXJDKEY".into(), format!("BYSC_{student}"))])
    }
}

impl super::Service {
    pub fn training_plan(&self) -> Result<TrainingPlan> {
        let _operation = self.operation.lock().unwrap();
        let student = self.current_student()?;
        let cached = self.cached_academic(&student)?;
        let plan = match cached.and_then(|value| project_training_plan(&value).ok()) {
            Some(plan) => plan,
            None => {
                let academic = self.academic_client()?.load(&student)?;
                project_training_plan(&academic)?
            }
        };
        self.ensure_current_student(&student)?;
        Ok(plan)
    }

    pub fn cached_training_plan(&self) -> Result<Option<TrainingPlan>> {
        let _operation = self.operation.lock().unwrap();
        let student = self.current_student()?;
        let plan = self
            .cached_academic(&student)?
            .as_ref()
            .map(project_training_plan)
            .transpose()?;
        self.ensure_current_student(&student)?;
        Ok(plan)
    }

    fn current_student(&self) -> Result<String> {
        self.credentials
            .load_profile()
            .map_err(Error::from)?
            .map(|profile| profile.student_id)
            .filter(|student| !student.trim().is_empty())
            .ok_or_else(|| Error::new(Failure::Session, "请先在应用中选择账户"))
    }

    fn ensure_current_student(&self, student: &str) -> Result<()> {
        let current = self.current_student()?;
        if current != student {
            return Err(Error::new(
                Failure::Permanent,
                "账户已切换，已取消过时的学业结果",
            ));
        }
        Ok(())
    }

    fn cached_academic(&self, student: &str) -> Result<Option<Value>> {
        let live = self.snapshot();
        if live.context.student == student {
            if live.academic.is_some() {
                return Ok(live.academic);
            }
        }
        let cached: Option<super::model::Snapshot> = self
            .cache
            .lock()
            .unwrap()
            .get(student, "workspace", "latest")
            .map_err(Error::from)?;
        Ok(cached
            .filter(|snapshot| snapshot.context.student == student)
            .and_then(|snapshot| snapshot.academic))
    }
}

fn project_training_plan(value: &Value) -> Result<TrainingPlan> {
    let summary = value
        .get("summary")
        .and_then(Value::as_array)
        .and_then(|rows| rows.first())
        .ok_or_else(|| Error::new(Failure::Protocol, "培养方案数据格式变化"))?;
    let modules = value
        .get("modules")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::new(Failure::Protocol, "培养方案课组格式变化"))?;
    let mut output = Vec::with_capacity(modules.len());
    for entry in modules {
        let module = entry
            .get("module")
            .filter(|module| module.is_object())
            .ok_or_else(|| Error::new(Failure::Protocol, "培养方案课组格式变化"))?;
        let courses = entry
            .get("courses")
            .and_then(Value::as_array)
            .ok_or_else(|| Error::new(Failure::Protocol, "培养方案课程格式变化"))?;
        let courses = courses
            .iter()
            .map(|course| TrainingCourse {
                code: text_field(course, &["KCH"]),
                name: text_field(course, &["KCM"]),
                credits: number_field(course.get("XF")),
                nature: text_field(course, &["KCXZDM_DISPLAY", "KCLBDM_DISPLAY"]),
            })
            .collect();
        output.push(TrainingModule {
            code: optional_text_field(module, "KZH"),
            parent_code: optional_parent_code(module.get("FKZH")),
            name: text_field(module, &["KZM"]),
            required_credits: number_field(module.get("YQXF")),
            courses,
        });
    }
    Ok(TrainingPlan {
        name: {
            let name = text_field(summary, &["PYFAMC"]);
            if name.is_empty() {
                "当前培养方案".into()
            } else {
                name
            }
        },
        required_credits: number_field(summary.get("YQXF")),
        modules: output,
    })
}

fn text_field(value: &Value, keys: &[&str]) -> String {
    protocol::field(value, keys).trim().to_string()
}

fn optional_text_field(value: &Value, key: &str) -> Option<String> {
    let value = text_field(value, &[key]);
    (!value.is_empty()).then_some(value)
}

fn optional_parent_code(value: Option<&Value>) -> Option<String> {
    let value = value.map(protocol::text).unwrap_or_default();
    let value = value.trim();
    (!value.is_empty() && value != "0" && value != "-1").then(|| value.to_string())
}

fn number_field(value: Option<&Value>) -> Option<f64> {
    let value = value?;
    let number = value
        .as_f64()
        .or_else(|| value.as_str().and_then(|value| value.trim().parse().ok()))?;
    number.is_finite().then_some(number)
}

/// 从 `dqxnxq.rows` 选当前学期。
///
/// 优先使用调用方给的学期（应用内 qw 课表的当前学期）；否则找 SFDQ/CURRENT/SFSY
/// 标记；最后才在唯一学期时取 rows[0]。禁止无条件取 rows[0]。
fn select_term(rows: &[Value], preferred: Option<&str>) -> Result<String> {
    let dm = |row: &Value| protocol::text(&row["DM"]).trim().to_string();
    if let Some(preferred) = preferred.map(str::trim).filter(|term| !term.is_empty()) {
        if rows.iter().any(|row| dm(row) == preferred) {
            return Ok(preferred.to_string());
        }
    }
    for row in rows {
        let current = ["SFDQ", "CURRENT", "SFSY"].iter().any(|key| {
            row.get(*key).is_some_and(|value| {
                value.as_str() == Some("1")
                    || value.as_i64() == Some(1)
                    || value.as_bool() == Some(true)
            })
        });
        if current {
            let term = dm(row);
            if !term.is_empty() {
                return Ok(term);
            }
        }
    }
    if rows.len() == 1 {
        let term = dm(&rows[0]);
        if !term.is_empty() {
            return Ok(term);
        }
    }
    Err(Error::new(
        Failure::Protocol,
        "无法识别当前教务学期，请先在教务页面选择学期后重试",
    ))
}

fn course_clock(start: &str, end: &str) -> Option<[u16; 2]> {
    fn minutes(value: &str) -> Option<u16> {
        let value = value.trim();
        let (hour, minute) = if value.contains(':') {
            let mut parts = value.split(':');
            let pair = (parts.next()?, parts.next()?);
            if parts.next().is_some_and(|s| s != "00") || parts.next().is_some() {
                return None;
            }
            pair
        } else if value.is_ascii() && (3..=4).contains(&value.len()) {
            value.split_at(value.len() - 2)
        } else {
            return None;
        };
        if minute.len() != 2 || hour.len() > 2 {
            return None;
        }
        let h = hour.parse::<u16>().ok()?;
        let m = minute.parse::<u16>().ok()?;
        (h < 24 && m < 60).then_some(h * 60 + m)
    }
    let pair = [minutes(start)?, minutes(end)?];
    (pair[0] < pair[1]).then_some(pair)
}

fn parse_weeks(mask: &str, raw: &str) -> Vec<u8> {
    let mut weeks = Vec::new();
    for (index, ch) in mask.trim().chars().enumerate() {
        if ch == '1' && index < 30 {
            weeks.push((index + 1) as u8);
        }
    }
    if !weeks.is_empty() {
        return weeks;
    }
    parse_raw_weeks(raw)
}

/// `SKZC` 缺失时的回退：解析 `1-16周`、`1-16周(单)`、`1-8,10-16周` 等文本。
fn parse_raw_weeks(raw: &str) -> Vec<u8> {
    let mut weeks = Vec::new();
    for token in raw.split(|ch: char| matches!(ch, ',' | '，' | '、' | ';' | '；' | ' ')) {
        if token.trim().is_empty() {
            continue;
        }
        let odd = token.contains('单');
        let even = token.contains('双');
        let numbers: Vec<u32> = token
            .split(|ch: char| !ch.is_ascii_digit())
            .filter_map(|part| part.parse::<u32>().ok())
            .collect();
        let (first, last) = match numbers.as_slice() {
            [] => continue,
            [value] => (*value, *value),
            [first, last, ..] => (*first, *last),
        };
        for week in first..=last.min(30) {
            if week == 0 || week > 30 {
                continue;
            }
            if (odd && week % 2 == 0) || (even && week % 2 == 1) {
                continue;
            }
            let week = week as u8;
            if !weeks.contains(&week) {
                weeks.push(week);
            }
        }
    }
    weeks.sort_unstable();
    weeks
}

fn rows<'a>(v: &'a Value, key: &str) -> Result<&'a Vec<Value>> {
    v["datas"][key]["rows"]
        .as_array()
        .ok_or_else(|| Error::new(Failure::Protocol, "学业接口格式变化，保留原数据"))
}

#[cfg(test)]
mod tests {
    use super::{course_clock, parse_raw_weeks, parse_weeks, project_training_plan};
    #[test]
    fn training_plan_projects_only_allowlisted_plan_fields() {
        use serde_json::{Value, json};

        let raw = json!({
            "summary": [{
                "PYFADM": "private-plan-code",
                "PYFAMC": "计算机科学与技术",
                "YQXF": "160.0",
                "WCXF": 108,
                "XH": "private-student-id",
                "GPA": 4.0,
            }],
            "modules": [{
                "module": {
                    "KZH": "major",
                    "FKZH": "0",
                    "KZM": "专业教育",
                    "YQXF": 90,
                    "WCXF": 70,
                    "SFTG": "1",
                },
                "courses": [{
                    "KCH": "CS101",
                    "KCM": "数据结构",
                    "XF": "4.0",
                    "KCXZDM_DISPLAY": "必修",
                    "CJ": "grade-secret",
                    "ZSCJ": "score-secret",
                    "XFJD": "point-secret",
                    "JDF": "credit-point-secret",
                    "SFTG": "1",
                    "SFXK": "1",
                    "XH": "private-student-id",
                }, {
                    "KCH": "CS201",
                    "KCM": "操作系统",
                    "XF": 4,
                    "KCLBDM_DISPLAY": "专业必修",
                    "CJ": "another-grade",
                }],
            }, {
                "module": {"KZH": "elective", "FKZH": "major", "KZM": "专业选修", "YQXF": 12},
                "courses": [],
            }],
            "calculatedAt": "private-calculation-time",
            "updatedAt": 123,
        });
        let plan = project_training_plan(&raw).unwrap();
        let output = serde_json::to_value(&plan).unwrap();
        assert_eq!(
            output,
            json!({
                "name": "计算机科学与技术",
                "requiredCredits": 160.0,
                "modules": [{
                    "code": "major",
                    "name": "专业教育",
                    "requiredCredits": 90.0,
                    "courses": [{
                        "code": "CS101",
                        "name": "数据结构",
                        "credits": 4.0,
                        "nature": "必修",
                    }, {
                        "code": "CS201",
                        "name": "操作系统",
                        "credits": 4.0,
                        "nature": "专业必修",
                    }],
                }, {
                    "code": "elective",
                    "parentCode": "major",
                    "name": "专业选修",
                    "requiredCredits": 12.0,
                    "courses": [],
                }],
            })
        );
        let encoded = output.to_string();
        for private_field in [
            "PYFADM",
            "WCXF",
            "SFTG",
            "SFXK",
            "CJ",
            "ZSCJ",
            "XFJD",
            "JDF",
            "GPA",
            "XH",
            "calculatedAt",
            "updatedAt",
        ] {
            assert!(
                !encoded.contains(private_field),
                "unexpected field: {private_field}"
            );
        }
        for private_value in [
            "private-plan-code",
            "private-student-id",
            "grade-secret",
            "score-secret",
            "point-secret",
            "credit-point-secret",
            "private-calculation-time",
        ] {
            assert!(
                !encoded.contains(private_value),
                "unexpected value: {private_value}"
            );
        }
        fn assert_no_identifier_keys(value: &Value) {
            match value {
                Value::Object(object) => {
                    for (key, value) in object {
                        assert!(!["student", "studentId", "studentCode"].contains(&key.as_str()));
                        assert_no_identifier_keys(value);
                    }
                }
                Value::Array(items) => items.iter().for_each(assert_no_identifier_keys),
                _ => {}
            }
        }
        assert_no_identifier_keys(&output);
    }

    #[test]
    fn training_plan_rejects_incomplete_snapshot_shape() {
        use serde_json::json;
        assert!(project_training_plan(&json!({"summary": [], "modules": []})).is_err());
        assert!(
            project_training_plan(&json!({"summary": [{}], "modules": [{"module": {}}]})).is_err()
        );
    }

    #[test]
    fn parses_explicit_course_times() {
        assert_eq!(course_clock("830", "09:25:00"), Some([510, 565]));
        assert_eq!(course_clock("12:35", "1350"), Some([755, 830]));
        assert_eq!(course_clock("2460", "1500"), None);
        assert_eq!(course_clock("1500", "1400"), None);
        assert_eq!(course_clock("1", "2"), None);
    }

    #[test]
    fn term_selection_prefers_known_term_then_current_marker() {
        use serde_json::json;
        let rows = vec![
            json!({"DM":"2025-2026-1","SFDQ":"0"}),
            json!({"DM":"2026-2027-1","SFDQ":"1"}),
        ];
        assert_eq!(
            super::select_term(&rows, Some("2025-2026-1")).unwrap(),
            "2025-2026-1"
        );
        assert_eq!(super::select_term(&rows, None).unwrap(), "2026-2027-1");
        assert!(super::select_term(&rows, Some("2024-2025-1")).is_ok());
        let ambiguous = vec![json!({"DM":"2025-2026-1"}), json!({"DM":"2026-2027-1"})];
        assert!(super::select_term(&ambiguous, None).is_err());
        assert_eq!(
            super::select_term(&[json!({"DM":"2026-2027-2"})], None).unwrap(),
            "2026-2027-2"
        );
    }

    #[test]
    fn week_mask_wins_over_text() {
        assert_eq!(parse_weeks("1101", "1-4周"), vec![1, 2, 4]);
        assert_eq!(parse_weeks("", "1-3周"), vec![1, 2, 3]);
    }

    #[test]
    fn raw_weeks_support_ranges_odd_even_and_segments() {
        assert_eq!(parse_raw_weeks("1-4周(单)"), vec![1, 3]);
        assert_eq!(parse_raw_weeks("1-4周(双)"), vec![2, 4]);
        assert_eq!(parse_raw_weeks("1-3,5周"), vec![1, 2, 3, 5]);
        assert_eq!(parse_raw_weeks("第2周"), vec![2]);
        assert!(parse_raw_weeks("待定").is_empty());
    }

    #[test]
    fn weeks_are_capped_at_thirty() {
        assert_eq!(parse_raw_weeks("1-40周").last(), Some(&30));
    }
}
