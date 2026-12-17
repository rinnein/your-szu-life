use szu_enrollment::enrollment::model::Query;
use szu_enrollment::enrollment::{Action, Store};
use crate::mcp::service::UnifiedSzuMcpService;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::tool;
use rmcp::tool_router;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tauri::Manager;

#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
pub struct SearchCoursesParams {
    /// 检索关键词（如课程名称、教师姓名、课程代码）
    pub keyword: String,
    /// 分类（默认 TJKC：推荐课程，或 FANKC：方案课程等）
    pub category: Option<String>,
    /// 分页页码，从 0 开始
    pub page: Option<u32>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
pub struct AcademicRecordParams {
    /// 是否强制从教务系统重新拉取并重算绩点
    pub recalculate: Option<bool>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
pub struct GradeParams {
    /// 只返回指定学期的课程成绩，例如 `2025-2026-1`；省略则返回全部学期
    pub term: Option<String>,
    /// 是否强制从教务系统重新拉取；默认 false，优先返回应用内已缓存的成绩
    pub refresh: Option<bool>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
pub struct ExamParams {
    /// 指定学期（如 `2026-2027-1`）；省略时使用当前学期
    pub term: Option<String>,
    /// 是否强制从教务系统重新拉取；默认 false，优先返回应用内 30 分钟缓存
    pub refresh: Option<bool>,
}

#[tool_router(router = enrollment_tools, vis = "pub(crate)")]
impl UnifiedSzuMcpService {
    #[tool(
        name = "enrollment_get_snapshot",
        description = "获取深大选课系统整体状态快照（当前开放选课批次、个人学分限制、抢课监控任务列表）。Android Cookie 验证与恢复使用共享原生服务，支持缺失完整 Cookie API 的内核和可序列化分区；不返回 Cookie。"
    )]
    pub async fn enrollment_get_snapshot(&self) -> Result<String, String> {
        let store = self.app.try_state::<Store>().ok_or("选课服务存储不可用")?;
        let service = store.0.clone();
        let value = tokio::task::spawn_blocking(move || {
            service.execute(Action::Snapshot).map_err(|e| e.message)
        })
        .await
        .map_err(|_| "任务执行失败".to_string())??;

        serde_json::to_string_pretty(&value).map_err(|e| format!("序列化失败: {e}"))
    }

    #[tool(
        name = "enrollment_get_selected_courses",
        description = "获取学生当前学期已成功选上的所有课程明细与授课教师、上课地点及学分"
    )]
    pub async fn enrollment_get_selected_courses(&self) -> Result<String, String> {
        let store = self.app.try_state::<Store>().ok_or("选课服务存储不可用")?;
        let service = store.0.clone();
        let value = tokio::task::spawn_blocking(move || {
            service.execute(Action::Selected).map_err(|e| e.message)
        })
        .await
        .map_err(|_| "任务执行失败".to_string())??;

        serde_json::to_string_pretty(&value).map_err(|e| format!("序列化失败: {e}"))
    }

    #[tool(
        name = "enrollment_search_courses",
        description = "检索全校可选开课信息（包括课程名称、课程代码、授课教师、校区、容量与余量）"
    )]
    pub async fn enrollment_search_courses(
        &self,
        Parameters(params): Parameters<SearchCoursesParams>,
    ) -> Result<String, String> {
        let store = self.app.try_state::<Store>().ok_or("选课服务存储不可用")?;
        let service = store.0.clone();
        let query = Query {
            category: params.category.unwrap_or_else(|| "TJKC".to_string()),
            keyword: params.keyword,
            page: params.page.unwrap_or(0),
        };
        let value = tokio::task::spawn_blocking(move || {
            service
                .execute(Action::Cache { query })
                .map_err(|e| e.message)
        })
        .await
        .map_err(|_| "任务执行失败".to_string())??;

        serde_json::to_string_pretty(&value).map_err(|e| format!("序列化失败: {e}"))
    }

    #[tool(
        name = "enrollment_get_academic_record",
        description = "提取本科教务系统成绩档案、历年所修课程成绩及当前平均学分绩点（GPA）"
    )]
    pub async fn enrollment_get_academic_record(
        &self,
        Parameters(params): Parameters<AcademicRecordParams>,
    ) -> Result<String, String> {
        let store = self.app.try_state::<Store>().ok_or("教务服务存储不可用")?;
        let service = store.0.clone();
        let recalculate = params.recalculate.unwrap_or(false);
        let value = tokio::task::spawn_blocking(move || {
            service
                .execute(Action::Academic { recalculate })
                .map_err(|e| e.message)
        })
        .await
        .map_err(|_| "任务执行失败".to_string())??;

        serde_json::to_string_pretty(&value).map_err(|e| format!("序列化失败: {e}"))
    }

    #[tool(
        name = "enrollment_get_grades",
        description = "查询本科教务系统逐学期课程成绩、学分与平均学分绩点（GPA）。默认返回应用内缓存，refresh=true 时重新访问教务系统；term 可只取一个学期。成绩与 GPA 属于隐私数据，仅返回用户要求的内容。"
    )]
    pub async fn enrollment_get_grades(
        &self,
        Parameters(params): Parameters<GradeParams>,
    ) -> Result<String, String> {
        let store = self.app.try_state::<Store>().ok_or("教务服务存储不可用")?;
        let service = store.0.clone();
        let refresh = params.refresh.unwrap_or(false);
        let cached = if refresh { None } else { service.grades() };
        let mut report = match cached {
            Some(report) => report,
            None => {
                let value = tokio::task::spawn_blocking(move || {
                    service.execute(Action::Grades).map_err(|e| e.message)
                })
                .await
                .map_err(|_| "任务执行失败".to_string())??;
                let grades = value
                    .get("grades")
                    .cloned()
                    .ok_or_else(|| "成绩快照缺失，请稍后重试".to_string())?;
                serde_json::from_value::<szu_enrollment::enrollment::model::GradeReport>(grades)
                    .map_err(|e| format!("成绩数据解析失败: {e}"))?
            }
        };
        if let Some(term) = params.term.filter(|term| !term.trim().is_empty()) {
            report.items.retain(|item| item.term_id == term);
        }
        serde_json::to_string_pretty(&report).map_err(|e| format!("序列化失败: {e}"))
    }

    #[tool(
        name = "enrollment_get_exams",
        description = "查询本科教务系统考试安排：已安排考试的时间、考场、座位号、监考教师，以及尚未安排考试的课程列表。默认返回 30 分钟内缓存，refresh=true 时重新访问教务系统；term 可指定学期（如 2026-2027-1）。"
    )]
    pub async fn enrollment_get_exams(
        &self,
        Parameters(params): Parameters<ExamParams>,
    ) -> Result<String, String> {
        let store = self.app.try_state::<Store>().ok_or("教务服务存储不可用")?;
        let service = store.0.clone();
        let report = tokio::task::spawn_blocking(move || {
            service.refresh_exams(params.term.as_deref(), params.refresh.unwrap_or(false))
        })
        .await
        .map_err(|_| "任务执行失败".to_string())??;
        serde_json::to_string_pretty(&report).map_err(|e| format!("序列化失败: {e}"))
    }

    #[tool(
        name = "enrollment_get_academic_progress",
        description = "分析本科毕业学分修读完成度（各类别必修/选修学分要求、已修学分与尚欠学分）"
    )]
    pub async fn enrollment_get_academic_progress(&self) -> Result<String, String> {
        let store = self.app.try_state::<Store>().ok_or("教务服务存储不可用")?;
        let service = store.0.clone();
        let value = tokio::task::spawn_blocking(move || {
            service
                .execute(Action::AcademicProgress)
                .map_err(|e| e.message)
        })
        .await
        .map_err(|_| "任务执行失败".to_string())??;

        serde_json::to_string_pretty(&value).map_err(|e| format!("序列化失败: {e}"))
    }
}
