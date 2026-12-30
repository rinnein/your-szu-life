use serde::{Deserialize, Serialize};

#[derive(
    schemars::JsonSchema, Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq, Hash,
)]
#[serde(rename_all = "camelCase")]
pub struct Campus {
    pub code: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    #[default]
    Campus,
    Webvpn,
}
impl Mode {
    pub fn origin(self) -> &'static str {
        match self {
            Self::Campus => "http://bkxk.szu.edu.cn",
            Self::Webvpn => "https://bkxk.webvpn.szu.edu.cn",
        }
    }
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Gear {
    Low,
    #[default]
    Medium,
    High,
    Ultra,
}
impl Gear {
    pub fn interval(self) -> u64 {
        match self {
            Self::Low => 60000,
            Self::Medium => 10000,
            Self::High => 1000,
            Self::Ultra => 250,
        }
    }
}
#[derive(schemars::JsonSchema, Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Course {
    /// 教务返回的课程性质，如必修或选修。
    #[serde(default)]
    pub nature: String,
    /// 当前批次本班推荐目录确认过的教学班。
    #[serde(default)]
    pub recommended: bool,
    pub id: String,
    pub code: String,
    pub name: String,
    pub teacher: String,
    pub category: String,
    pub credits: Option<f64>,
    pub schedule: String,
    pub capacity: Option<i64>,
    pub remaining: Option<i64>,
    pub campus: String,
    pub main_select: Option<bool>,
    pub has_test: bool,
    #[serde(default)]
    pub test_ids: Vec<String>,
    #[serde(default)]
    pub rank: Option<u8>,
    #[serde(default)]
    pub first_count: Option<u32>,
    #[serde(default)]
    pub is_mooc: bool,
    #[serde(default)]
    pub conflict: bool,
    #[serde(default)]
    pub teaching_campuses: Vec<Campus>,
    #[serde(default)]
    pub section: String,
    #[serde(default)]
    pub note: String,
}

/// 教务固定课表中的一个排课槽（eHall `wdkb/xskcb`）。
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SemesterCourse {
    pub name: String,
    pub teacher: String,
    pub classroom: String,
    /// 1-7，周一到周日。
    pub weekday: u8,
    /// 保留作息表以外的节次，仅有时间时为 0。
    pub start_period: u8,
    pub end_period: u8,
    /// 学校明确返回的起止分钟，旧缓存或仅有节次时缺省。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock: Option<[u16; 2]>,
    /// 需要上课的周次（1 起）。
    pub weeks: Vec<u8>,
    /// 原始周次文本（如 `1-16周(单)`）。
    pub raw_weeks: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SemesterSchedule {
    pub term: String,
    pub courses: Vec<SemesterCourse>,
}

/// 一条课程成绩（eHall `cjcx/xscjcxtjgl`）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradeItem {
    pub term_id: String,
    pub term_name: String,
    pub course_code: String,
    pub course_name: String,
    /// 课程性质（必修/选修等）。
    pub nature: String,
    pub credit: Option<f64>,
    /// 取得学分（`QDXF`）。
    pub earned_credit: Option<f64>,
    /// 总成绩；等级制课程是「优秀/良好」等文本。
    pub score: String,
    /// 等级成绩（`DJCJMC`），与百分制成绩并存时单独展示。
    pub grade: String,
    /// 课程绩点（`XFJD`）。
    pub grade_point: Option<f64>,
    /// 学分绩点（`JDF`），缺失时由 `credit × grade_point` 兜底。
    pub credit_grade_point: Option<f64>,
    /// 课序号。
    pub section: String,
    pub exam_date: String,
    /// 是否有效；无效成绩保留展示但不计入 GPA。
    pub valid: bool,
}

/// 一个学期的成绩汇总。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradeTerm {
    pub term_id: String,
    pub term_name: String,
    /// 修读学分（`ΣXF`）。
    pub selected_credits: f64,
    /// 取得学分（`ΣQDXF`）。
    pub earned_credits: f64,
    /// 学期平均学分绩点，无有效绩点时为空。
    pub average_grade_point: Option<f64>,
    /// 取得学分 / 修读学分，百分比。
    pub percent: Option<f64>,
    pub item_count: usize,
}

/// 全部成绩与 GPA 汇总。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradeReport {
    pub items: Vec<GradeItem>,
    /// 按学期倒序。
    pub terms: Vec<GradeTerm>,
    /// 总平均学分绩点。
    pub gpa: Option<f64>,
    pub selected_credits: f64,
    pub earned_credits: f64,
    pub item_count: usize,
    pub updated_at: i64,
}

/// 一条已安排的考试（eHall `wdksapMobile/ksap`）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExamItem {
    pub id: String,
    pub term_id: String,
    pub course_code: String,
    pub course_name: String,
    pub exam_name: String,
    pub date: String,
    pub start_time: String,
    pub end_time: String,
    pub display_time: String,
    pub start_at: Option<i64>,
    pub end_at: Option<i64>,
    pub location: String,
    pub room_code: String,
    pub seat_no: String,
    pub exam_no: String,
    pub teacher: String,
    pub college: String,
    pub credits: Option<f64>,
    pub arrange_mode: String,
}

/// 尚未安排时间地点的考试课程。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnscheduledExam {
    pub course_code: String,
    pub course_name: String,
    pub teacher: String,
    pub section: String,
    pub credits: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExamTerm {
    pub id: String,
    pub name: String,
}

/// 一个学期的考试安排。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExamReport {
    pub term_id: String,
    pub term_name: String,
    pub terms: Vec<ExamTerm>,
    pub items: Vec<ExamItem>,
    pub unscheduled: Vec<UnscheduledExam>,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Context {
    pub student: String,
    pub term: String,
    pub batch: String,
    pub campus: String,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    #[default]
    Pending,
    Monitoring,
    Dropping,
    Selecting,
    Restoring,
    Uncertain,
    Completed,
    Stopped,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub course: Course,
    pub old_course: Option<Course>,
    pub threshold: u32,
    pub group: Option<String>,
    pub priority: i32,
    pub gear: Gear,
    pub failures: u32,
    #[serde(default)]
    pub attempts: u64,
    pub phase: Phase,
    pub message: String,
    pub next_at: i64,
    pub started_at: Option<i64>,
    pub enabled: bool,
    pub pending: Option<PendingWrite>,
    #[serde(default)]
    pub one_shot: bool,
    #[serde(default)]
    pub goal_observed: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingWrite {
    pub class_id: String,
    pub dropping: bool,
    pub phase: Phase,
    pub sent_at: i64,
    #[serde(default)]
    pub accepted: bool,
}
impl Task {
    pub fn failed(&mut self) {
        self.failures += 1;
        let lower = match self.gear {
            Gear::Ultra if self.failures >= 5 => Some(Gear::High),
            Gear::High if self.failures >= 30 => Some(Gear::Medium),
            _ => None,
        };
        if let Some(gear) = lower {
            self.gear = gear;
            self.failures = 0;
        }
    }
    pub fn switch_gear(&mut self, gear: Gear) {
        self.gear = gear;
        self.failures = 0;
    }
    pub fn active(&self) -> bool {
        self.enabled && !matches!(self.phase, Phase::Completed | Phase::Stopped)
    }
    pub fn confirmed(&mut self, selected: bool) {
        let Some(pending) = self.pending.clone() else {
            return;
        };
        if selected == pending.dropping {
            return;
        }
        self.pending = None;
        self.message.clear();
        match pending.phase {
            Phase::Dropping => {
                self.phase = Phase::Selecting;
                self.switch_gear(Gear::Ultra);
            }
            Phase::Restoring => {
                self.phase = Phase::Monitoring;
                self.switch_gear(Gear::Medium);
            }
            _ => {
                self.phase = Phase::Completed;
                self.enabled = false;
            }
        }
        self.next_at = 0;
    }
    pub fn rejected(&mut self, full: bool, permanent: bool, message: String) {
        let phase = self.pending.take().map(|p| p.phase).unwrap_or(self.phase);
        self.phase = phase;
        self.message = message;
        self.failed();
        if full && phase == Phase::Selecting && self.old_course.is_some() {
            self.phase = Phase::Restoring;
            self.switch_gear(Gear::Ultra);
            self.next_at = 0;
        } else if permanent || phase == Phase::Dropping || self.one_shot {
            self.enabled = false;
        }
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    pub mode: Mode,
    pub latency: Option<u64>,
    pub needs_2fa: bool,
    pub message: String,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Authentication {
    #[default]
    Unknown,
    Authenticated,
    Expired,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Admission {
    #[default]
    Unchecked,
    Ready,
    Restricted,
    Initializing,
    Unavailable,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub mode: Mode,
    pub context: Context,
    #[serde(default)]
    pub student_campus: Option<Campus>,
    #[serde(default)]
    pub manual_batch: bool,
    pub logged_in: bool,
    #[serde(default)]
    pub authentication: Authentication,
    #[serde(default)]
    pub admission: Admission,
    #[serde(default)]
    pub admission_message: String,
    pub message: String,
    pub courses: Vec<Course>,
    pub selected: Vec<Course>,
    pub tasks: Vec<Task>,
    pub pins: Vec<String>,
    #[serde(default)]
    pub catalog_prefs: super::catalog::Preferences,
    #[serde(default)]
    pub stage: String,
    #[serde(default)]
    pub batch_name: String,
    #[serde(default)]
    pub deadline: String,
    #[serde(default)]
    pub closed: bool,
    #[serde(default)]
    pub plan: super::plan::Plan,
    pub updated_at: Option<i64>,
    #[serde(default, skip_deserializing)]
    pub refreshing: bool,
    #[serde(default, skip_deserializing)]
    pub refresh_error: String,
    pub complete: bool,
    pub running: bool,
    pub query: Query,
    pub academic: Option<serde_json::Value>,
    #[serde(default)]
    pub grades: Option<GradeReport>,
    #[serde(default)]
    pub exams: Option<ExamReport>,
    #[serde(default)]
    pub academic_recalculation: Option<i64>,
}
#[derive(schemars::JsonSchema, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Query {
    pub category: String,
    pub keyword: String,
    pub page: u32,
}
impl Default for Query {
    fn default() -> Self {
        Self {
            category: "TJKC".into(),
            keyword: String::new(),
            page: 0,
        }
    }
}
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskInput {
    pub course: Course,
    pub old_course: Option<Course>,
    pub threshold: u32,
    pub group: Option<String>,
    pub priority: i32,
    pub gear: Gear,
    pub start_at: Option<i64>,
    pub risk_confirmed: bool,
    #[serde(default)]
    pub one_shot: bool,
}

impl Snapshot {
    pub fn authenticated(&mut self) {
        self.authentication = Authentication::Authenticated;
        self.logged_in = true;
    }
    pub fn admission_failure(&mut self, error: &super::protocol::Error) {
        use super::protocol::Failure;
        self.admission_message = error.message.clone();
        self.admission = match error.kind {
            Failure::AdmissionRestricted => {
                self.authenticated();
                Admission::Restricted
            }
            Failure::Session | Failure::Needs2fa => {
                self.authentication = Authentication::Expired;
                self.logged_in = false;
                Admission::Unchecked
            }
            Failure::Initializing => Admission::Initializing,
            _ => Admission::Unavailable,
        };
    }
    pub fn can_select(&self) -> bool {
        self.authentication == Authentication::Authenticated && self.admission == Admission::Ready
    }
}

pub fn reconcile_membership(task: &mut Task, selected: &[Course]) {
    let standalone_drop =
        task.old_course.is_none() && task.pending.as_ref().is_some_and(|p| p.dropping);
    if let Some(p) = task.pending.as_ref() {
        let present = selected.iter().any(|c| c.id == p.class_id);
        task.confirmed(present);
    }
    if standalone_drop {
        return;
    }
    let target = selected.iter().any(|c| c.id == task.course.id);
    if target && (task.active() || task.goal_observed) {
        if task.pending.is_some() {
            task.goal_observed = true;
            task.message = "目标课程已选中，正在核验未决操作".into();
        } else {
            task.phase = Phase::Completed;
            task.enabled = false;
            task.goal_observed = false;
            task.message = "已确认目标课程选课成功".into();
        }
    } else if task.goal_observed && task.pending.is_none() {
        task.enabled = false;
        task.phase = Phase::Stopped;
        task.message = "官网已改变课程选择，任务已停止".into();
    } else if task.active()
        && task.phase == Phase::Monitoring
        && task
            .old_course
            .as_ref()
            .is_some_and(|old| !selected.iter().any(|c| c.id == old.id))
    {
        task.enabled = false;
        task.message = "旧课已发生变更，已暂停此换课任务；请核对官网结果".into();
    }
}
