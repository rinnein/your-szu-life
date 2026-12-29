use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub fn text(value: &Value) -> String {
    match value {
        Value::String(v) => v.clone(),
        Value::Number(v) => v.to_string(),
        _ => String::new(),
    }
}
pub fn number(value: &Value) -> f64 {
    value
        .as_f64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
}
pub fn id(value: &Value) -> Option<String> {
    let id = text(value).parse::<u64>().ok()?;
    (id > 0).then(|| id.to_string())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Course {
    pub id: String,
    pub title: String,
    pub semester: String,
    pub organization: String,
    pub weeks: String,
    #[serde(default)]
    pub end_date: String,
    #[serde(default)]
    pub status: String,
}
fn parse_courses_page(value: &Value) -> Result<(Vec<Course>, u64), String> {
    let rows = value["data"].as_array().ok_or("课程列表格式无效")?;
    let pages = text(&value["page"]["pages"])
        .parse::<u64>()
        .map_err(|_| "课程分页格式无效")?;
    if pages > 1000 {
        return Err("课程分页超过支持范围".into());
    }
    let courses = rows
        .iter()
        .filter_map(|row| {
            Some(Course {
                id: id(&row["id"])?,
                title: text(&row["parent_name"]),
                semester: text(&row["name"]),
                organization: text(&row["org_name"]),
                weeks: text(&row["weeks"]),
                end_date: text(&row["end_time"]),
                status: text(&row["status"]),
            })
        })
        .collect();
    Ok((courses, pages))
}

/// 常规在修状态。34 还需按结课日期判断。
pub fn is_active_status(status: &str) -> bool {
    matches!(status, "31" | "32" | "33")
}

pub fn is_active_course(course: &Course) -> bool {
    let today = chrono::Utc::now().with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap()).date_naive();
    is_active_course_on(course, today)
}

pub(super) fn is_active_course_on(course: &Course, today: chrono::NaiveDate) -> bool {
    if course.status != "34" {
        return is_active_status(&course.status);
    }
    // 部分课程永久停在 34，只保留至结课后一个自然月（含当日）。
    let date = course.end_date.trim().split([' ', 'T']).next().unwrap_or_default();
    chrono::NaiveDate::parse_from_str(&date.replace('/', "-"), "%Y-%m-%d")
        .ok()
        .and_then(|end| end.checked_add_months(chrono::Months::new(1)))
        .is_some_and(|deadline| today <= deadline)
}

/// 复习/考试阶段：仍保留课程与考核入口，但不能再刷视频、做测验/作业或参与讨论。
pub fn is_review_status(status: &str) -> bool {
    matches!(status, "32" | "33" | "34")
}

pub fn courses_page(value: &Value) -> Result<(Vec<Course>, u64), String> {
    let (courses, pages) = parse_courses_page(value)?;
    let active = courses
        .into_iter()
        .filter(|course| is_active_course(course))
        .collect();
    Ok((active, pages))
}

/// 用户“学过”的全部课程（含已结课/已退课），仅用于题库众包补齐时按 cid 询问服务端。
pub fn learned_courses_page(value: &Value) -> Result<(Vec<Course>, u64), String> {
    parse_courses_page(value)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub concurrency: usize,
    pub report_interval_sec: u64,
    pub speed_multiplier: f64,
    pub dry_run: bool,
    #[serde(default = "default_discussion_enabled")]
    pub discussion_enabled: bool,
    #[serde(default = "default_discussion_content")]
    pub discussion_content: String,
    #[serde(default = "default_discussion_interval_min")]
    pub discussion_interval_min: u64,
    #[serde(default = "default_qa_server_url")]
    pub qa_server_url: String,
}
pub const DEFAULT_QA_SERVER_URL: &str = "https://uooc.rinne.in";

fn default_discussion_enabled() -> bool {
    true
}
fn default_discussion_content() -> String {
    "要好好学习".into()
}
fn default_discussion_interval_min() -> u64 {
    30
}
fn default_qa_server_url() -> String {
    DEFAULT_QA_SERVER_URL.into()
}
pub fn normalize_qa_url(raw: &str) -> Result<String, String> {
    let raw = raw.trim().trim_end_matches('/');
    if raw.is_empty() {
        return Ok(DEFAULT_QA_SERVER_URL.into());
    }
    let url = reqwest::Url::parse(raw).map_err(|_| "题库服务地址无效")?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("题库服务地址需使用 HTTP 或 HTTPS，不能包含凭据或路径错误".into());
    }
    Ok(url.as_str().trim_end_matches('/').into())
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            concurrency: 3,
            report_interval_sec: 20,
            speed_multiplier: 2.0,
            dry_run: false,
            discussion_enabled: true,
            discussion_content: default_discussion_content(),
            discussion_interval_min: default_discussion_interval_min(),
            qa_server_url: default_qa_server_url(),
        }
    }
}
impl Settings {
    pub fn validate(&self) -> Result<(), String> {
        if self.concurrency == 0
            || self.concurrency > tokio::sync::Semaphore::MAX_PERMITS
            || self.report_interval_sec == 0
            || self.report_interval_sec > 86400
            || !self.speed_multiplier.is_finite()
            || self.speed_multiplier <= 0.0
            || !(self.report_interval_sec as f64 * self.speed_multiplier).is_finite()
            || (self.discussion_enabled && self.discussion_content.trim().is_empty())
            || !(1..=1440).contains(&self.discussion_interval_min)
        {
            return Err(
                "并发数和间隔必须为正整数，间隔不超过一天，倍率必须为有效正数，讨论文案不能为空"
                    .into(),
            );
        }
        if !self.qa_server_url.trim().is_empty() {
            normalize_qa_url(&self.qa_server_url)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum DiscussionStatus {
    #[default]
    Idle,
    WaitingCooldown,
    Eligible,
    Sending,
    Completed,
    Skipped,
    Failed,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DiscussionCourseState {
    pub status: DiscussionStatus,
    pub message: String,
    pub updated_at_ms: i64,
    #[serde(default)]
    pub last_tid: Option<String>,
    #[serde(default)]
    pub last_sent_at_ms: Option<i64>,
    #[serde(default)]
    pub processed_tids: Vec<String>,
    #[serde(default)]
    #[serde(alias = "lastPercent")]
    pub last_completion_ratio: Option<f64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DiscussionStoreState {
    #[serde(default)]
    pub account_id: String,
    #[serde(default)]
    pub last_sent_at_ms: Option<i64>,
    #[serde(default)]
    pub courses: BTreeMap<String, DiscussionCourseState>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct User {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum SessionStatus {
    #[default]
    Checking,
    Ready,
    LoginRequired,
    NetworkError,
    LoggingIn,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum TaskStatus {
    Queued,
    Running,
    Paused,
    Stopped,
    AwaitingLogin,
    SystemPaused,
    Completed,
    DryRun,
    Blocked,
    Failed,
    AwaitingDecision,
}
impl TaskStatus {
    pub fn active(&self) -> bool {
        matches!(self, Self::Queued | Self::Running)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoState {
    pub resource_id: String,
    pub title: String,
    pub status: TaskStatus,
    pub position: f64,
    pub duration: Option<f64>,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CourseTask {
    pub course: Course,
    pub account_id: String,
    pub desired_running: bool,
    pub status: TaskStatus,
    pub message: String,
    pub videos: Vec<VideoState>,
    #[serde(default)]
    pub generation: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedState {
    pub settings: Settings,
    pub tasks: Vec<CourseTask>,
    #[serde(default)]
    pub quizzes: std::collections::BTreeMap<String, super::quiz::model::QuizState>,
    #[serde(default)]
    pub discussion: DiscussionStoreState,
    #[serde(default)]
    pub qa_api_key: Option<String>,
    #[serde(default)]
    pub initial_qa_bootstrapped_accounts: std::collections::HashSet<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub revision: u64,
    pub session: SessionStatus,
    pub user: Option<User>,
    pub courses: Vec<Course>,
    pub settings: Settings,
    pub tasks: Vec<CourseTask>,
    pub message: String,
    pub logs: Vec<String>,
    #[serde(default)]
    pub progress: std::collections::HashMap<String, super::progress::ProgressEntry>,
    #[serde(default)]
    pub checkins: std::collections::HashMap<String, super::checkin::CheckinState>,
    #[serde(default)]
    pub quizzes: std::collections::BTreeMap<String, super::quiz::model::QuizState>,
    #[serde(default)]
    pub discussions: BTreeMap<String, DiscussionCourseState>,
    #[serde(default)]
    pub discussion_cooldown_until_ms: Option<i64>,
}
impl Default for Snapshot {
    fn default() -> Self {
        Self {
            revision: 0,
            session: SessionStatus::Checking,
            user: None,
            courses: vec![],
            settings: Settings::default(),
            tasks: vec![],
            message: String::new(),
            logs: vec![],
            progress: Default::default(),
            checkins: Default::default(),
            quizzes: Default::default(),
            discussions: Default::default(),
            discussion_cooldown_until_ms: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExamTask {
    pub id: String,
    pub title: String,
    pub cid: String,
    #[serde(default)]
    pub course_name: String,
    #[serde(default)]
    pub start_time: String,
    #[serde(default)]
    pub end_time: String,
    #[serde(default)]
    pub limit_time: u64,
    #[serde(default)]
    pub status: i32,
    #[serde(default)]
    pub status_text: String,
    #[serde(default)]
    pub status_code: i32,
    #[serde(default)]
    pub can_do: bool,
    #[serde(default)]
    pub can_view: bool,
    #[serde(default)]
    pub can_eval: bool,
    #[serde(default)]
    pub chance: u32,
    #[serde(default)]
    pub submit_count: u32,
    #[serde(default)]
    pub score: Option<f64>,
    #[serde(default)]
    pub paper_id: Option<String>,
    pub task_id: String,
    #[serde(default)]
    pub chapter_text: Option<String>,
    #[serde(default)]
    pub section_text: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExamPaper {
    pub task_id: String,
    pub title: String,
    pub cid: String,
    #[serde(default)]
    pub limit_time: u64,
    pub questions: Vec<super::quiz::model::Question>,
    #[serde(default)]
    pub answers: super::quiz::model::Answers,
    /// 官网公布的标准答案（与 `answers` 中的学生作答分离，避免混淆）。
    #[serde(default)]
    pub correct_answers: super::quiz::model::Answers,
    /// 官网判定为错误/需要排除的选项。
    #[serde(default)]
    pub wrong_answers: super::quiz::model::Answers,
    /// 官网逐题判分结果（对/错、得分），仅供已提交试卷展示。
    #[serde(default)]
    pub question_results: std::collections::BTreeMap<String, super::quiz::qa::QuestionOutcome>,
    #[serde(default)]
    pub reviews: Vec<super::quiz::model::Review>,
    #[serde(default)]
    pub is_submitted: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HomeworkTask {
    pub id: String,
    pub title: String,
    pub cid: String,
    #[serde(default)]
    pub course_name: String,
    #[serde(default)]
    pub start_time: String,
    #[serde(default)]
    pub end_time: String,
    #[serde(default)]
    pub status: i32,
    #[serde(default)]
    pub status_text: String,
    #[serde(default)]
    pub status_code: i32,
    #[serde(default)]
    pub can_do: bool,
    #[serde(default)]
    pub can_view: bool,
    #[serde(default)]
    pub can_eval: bool,
    #[serde(default)]
    pub chance: u32,
    #[serde(default)]
    pub submit_count: u32,
    #[serde(default)]
    pub score: Option<f64>,
    #[serde(default)]
    pub paper_id: Option<String>,
    pub task_id: String,
    #[serde(default)]
    pub has_eval: bool,
    #[serde(default)]
    pub eval_status: Option<String>,
    #[serde(default)]
    pub chapter_text: Option<String>,
    #[serde(default)]
    pub section_text: Option<String>,
    #[serde(default)]
    pub res_id: Option<String>,
    #[serde(default)]
    pub commit_time: Option<String>,
    #[serde(default)]
    pub do_time: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PeerSubmission {
    pub eval_id: String,
    #[serde(default)]
    pub student_task_id: Option<String>,
    #[serde(default)]
    pub answers: super::quiz::model::Answers,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub score: Option<f64>,
    #[serde(default)]
    pub comments: Option<String>,
    #[serde(default)]
    pub is_evaluated: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PeerEvalTask {
    pub cid: String,
    pub tid: String,
    pub title: String,
    #[serde(default)]
    pub course_name: String,
    #[serde(default)]
    pub start_time: String,
    #[serde(default)]
    pub end_time: String,
    #[serde(default)]
    pub total_count: u32,
    #[serde(default)]
    pub completed_count: u32,
    #[serde(default)]
    pub submissions: Vec<PeerSubmission>,
}

impl Snapshot {
    pub fn update_courses(&mut self, user: User, courses: Vec<Course>) {
        for task in self
            .tasks
            .iter_mut()
            .filter(|task| task.account_id == user.id)
        {
            if let Some(course) = courses.iter().find(|course| course.id == task.course.id) {
                task.course.clone_from(course);
            }
        }
        self.user = Some(user);
        self.courses = courses;
    }
}

#[derive(Clone)]
pub struct Video {
    pub cid: String,
    pub chapter: String,
    pub section: String,
    pub subsection: Option<String>,
    pub resource: String,
    pub title: String,
    pub source: String,
    pub position: f64,
    pub task_type: String,
    pub task_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BankRebuildProgress {
    pub stage: String,
    pub cid: String,
    pub course_name: String,
    pub tid: Option<String>,
    pub task_name: Option<String>,
    pub question_id: Option<String>,
    pub question_stem: Option<String>,
    pub current: usize,
    pub total: usize,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QaPrepareProgress {
    /// 阶段：tasks=读取课程题组, questions=保存题目到本地题库, matching=本地匹配
    pub stage: String,
    /// 当前已处理数量
    pub current: usize,
    /// 总数
    pub total: usize,
    /// 阶段说明文字
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QaPrepareStats {
    /// 分享服务返回的题组数量
    pub task_groups: usize,
    /// 写入本地题库的题目数量
    pub questions_loaded: usize,
    /// 本地匹配命中的题目数量
    pub matched: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QaPrepareResult {
    /// 题号到答案的映射
    pub answers: BTreeMap<String, Vec<String>>,
    /// 匹配理由与概率说明
    pub reviews: Vec<crate::uooc::quiz::model::Review>,
    /// 题库明确排除的错误选项，供 AI 答题参考
    pub wrong_options: BTreeMap<String, Vec<String>>,
    /// 本次预匹配统计
    pub stats: QaPrepareStats,
    /// 题号到本地题库匹配信息（锁定状态、置信度与模糊匹配证据）
    #[serde(default)]
    pub matches: std::collections::BTreeMap<String, crate::uooc::quiz::model::QaMatchInfo>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskAction {
    Pause,
    Resume,
    Stop,
    Delete,
}

/// 题库自动同步/构建计划：由后端周期任务决定，供题库页展示「下次自动同步时间」。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BankSyncSchedule {
    /// 上一次周期同步启动的时间（毫秒时间戳，0 表示尚未运行过）。
    pub last_at_ms: i64,
    /// 当前档位的同步间隔秒数（0 表示尚未确定）。
    pub interval_sec: u64,
    /// 预计下一次自动同步/构建时间（毫秒时间戳，0 表示未知）。
    pub next_at_ms: i64,
}

pub fn multiplier(request: usize, target: f64) -> f64 {
    match request {
        1 => 1.0_f64.min(target),
        2 => 1.5_f64.min(target),
        3 => 2.0_f64.min(target),
        _ => target,
    }
}
