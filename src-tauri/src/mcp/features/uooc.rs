use crate::mcp::answer_buffer;
use crate::mcp::images;
use crate::mcp::service::UnifiedSzuMcpService;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::tool;
use rmcp::tool_router;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tauri::Emitter;
use szu_uooc::uooc::{quiz::model::{Question, QaMatchEvidence, Review}, service};

#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
pub struct CourseIdsParams {
    /// 目标课程 ID 列表（留空表示所有当前正在修读的课程）
    pub course_ids: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
pub struct CourseIdParam {
    /// 目标课程 ID（留空表示查询全部课程）
    pub course_id: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct SearchQaParams {
    /// 检索题目的关键词或完整题干
    pub query: String,
    /// 自定义题库服务器地址（可选，默认使用客户端配置）
    pub server_url: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub(crate) struct SolveQuestionParams {
    /// 题目列表，包含题干、选项等完整信息
    pub questions: Vec<Question>,
    /// 题库明确排除的错误选项（题号→选项列表），用于缩小 AI 选择范围
    pub wrong_options: Option<BTreeMap<String, Vec<String>>>,
    /// 题库模糊匹配证据（含辅助答案与参考题干），供 AI 参考
    pub qa_match_evidence: Option<Vec<QaMatchEvidence>>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub(crate) struct PrepareQaParams {
    /// 目标课程 ID
    pub cid: String,
    /// 需要匹配的试卷题目列表（可选；留空只做题库落库）
    pub questions: Option<Vec<Question>>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub(crate) struct ExamPaperParams {
    /// 课程 ID（如 669673711）
    pub cid: String,
    /// 试卷/测验/作业任务 ID（如 1780089712）
    pub task_id: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub(crate) struct MatchPaperQaParams {
    /// 试卷题目列表（通常来自 uooc_get_exam_paper 的 questions）
    pub questions: Vec<Question>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
pub(crate) struct LocalBankQueryParams {
    /// 按课程 ID 过滤（可选）
    pub cid: Option<String>,
    /// 按题组 ID 过滤（可选）
    pub tid: Option<String>,
    /// 按题干关键词过滤（可选）
    pub stem: Option<String>,
    /// 返回条数上限，默认 50，最大 200
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub(crate) struct ProposeExamAnswersParams {
    /// 课程 ID
    pub cid: String,
    /// 试卷任务 ID
    pub task_id: String,
    /// 建议的答案（题号→选项 ID 或填空文本），允许只提交部分题目
    pub answers: BTreeMap<String, Vec<String>>,
    /// 与 answers 配套的判题原因/解析（可选，每条含 question_id、answers、message）
    pub reviews: Option<Vec<Review>>,
    /// 是否先清空该试卷之前已缓冲的建议（默认 false，按题号增量合并）
    pub replace_existing: Option<bool>,
}

/// 把题干、选项与图片列表中的图片引用登记为本地回环代理 URL。
fn proxy_question_images(q: &mut Question) {
    q.text = images::rewrite_markdown_images(&q.text);
    for option in &mut q.options {
        option.text = images::rewrite_markdown_images(&option.text);
    }
    for image in &mut q.images {
        if !image.is_empty() {
            *image = images::proxy_url(image);
        }
    }
}

#[tool_router(router = uooc_tools, vis = "pub(crate)")]
impl UnifiedSzuMcpService {
    #[tool(
        name = "uooc_get_courses",
        description = "获取当前学期正在修读的全部 UOOC 优课联盟慕课列表，以及各小节与视频的综合完成度百分比（courses 与 progress）。Android Cookie 验证与恢复使用共享原生服务，支持缺失完整 Cookie API 的内核和可序列化分区；不返回 Cookie。"
    )]
    pub async fn uooc_get_courses(&self) -> Result<String, String> {
        let service = service(&self.app)?;
        let snapshot = service.snapshot();
        serde_json::to_string_pretty(&serde_json::json!({
            "courses": snapshot.courses,
            "progress": snapshot.progress,
        }))
        .map_err(|e| format!("序列化失败: {e}"))
    }

    #[tool(
        name = "uooc_refresh_progress",
        description = "强制从 UOOC 优课联盟官方服务器同步指定课程或全部课程的最新章节完成进度"
    )]
    pub async fn uooc_refresh_progress(
        &self,
        Parameters(params): Parameters<CourseIdsParams>,
    ) -> Result<String, String> {
        let service = service(&self.app)?;
        let ids: Vec<String> = if let Some(ids) = params.course_ids {
            ids
        } else {
            service
                .snapshot()
                .courses
                .into_iter()
                .map(|c| c.id)
                .collect()
        };
        service.refresh_progress(ids, false).await;
        Ok("已刷新课程进度".to_string())
    }

    #[tool(
        name = "uooc_checkin",
        description = "对在修的 UOOC 慕课执行自动日常打卡与考勤签到任务"
    )]
    pub async fn uooc_checkin(
        &self,
        Parameters(params): Parameters<CourseIdsParams>,
    ) -> Result<String, String> {
        let service = service(&self.app)?;
        let ids = params.course_ids.unwrap_or_default();
        service.enqueue_checkins(ids, szu_uooc::uooc::checkin::CheckinSource::Manual)?;
        Ok("已启动签到任务".to_string())
    }

    #[tool(
        name = "uooc_list_quizzes_and_exams",
        description = "查询指定课程或全部在修和复习课程（含结课一个月内的状态 34 课程）的测验（Quizzes）、平时课后作业（Homeworks）与期末考试列表"
    )]
    pub async fn uooc_list_quizzes_and_exams(
        &self,
        Parameters(params): Parameters<CourseIdParam>,
    ) -> Result<String, String> {
        let service = service(&self.app)?;
        let cid = params.course_id.as_deref();
        let quizzes = service.list_quizzes(cid).await?;
        let homeworks = service.list_homeworks(cid).await?;
        let exams = service.list_exams(cid).await?;
        serde_json::to_string_pretty(&serde_json::json!({
            "quizzes": quizzes,
            "homeworks": homeworks,
            "exams": exams,
        }))
        .map_err(|e| format!("序列化失败: {e}"))
    }

    #[tool(
        name = "uooc_get_exam_paper",
        description = "获取指定测验/作业/期末考试的全部题目、选项、当前已保存作答、官网标准答案与逐题解析。题干/选项中的图片会被登记为本地回环图片代理 URL（http://127.0.0.1:<MCP端口>/image/<token>），可直接由外部 Agent 拉取显示；stdio 模式下保留原始引用。"
    )]
    pub async fn uooc_get_exam_paper(
        &self,
        Parameters(params): Parameters<ExamPaperParams>,
    ) -> Result<String, String> {
        let service = service(&self.app)?;
        let mut paper = service.get_exam_paper(&params.cid, &params.task_id).await?;
        for q in &mut paper.questions {
            proxy_question_images(q);
        }
        serde_json::to_string_pretty(&paper).map_err(|e| format!("序列化失败: {e}"))
    }

    #[tool(
        name = "uooc_match_paper_qa",
        description = "只读查询给定题目在本地题库中的匹配答案、匹配理由与题库明确排除的错误选项；不写缓存、不修改运行状态"
    )]
    pub async fn uooc_match_paper_qa(
        &self,
        Parameters(params): Parameters<MatchPaperQaParams>,
    ) -> Result<String, String> {
        let service = service(&self.app)?;
        let (answers, reviews, wrong_options) =
            service.qa_reviews_for_questions(params.questions).await?;
        serde_json::to_string_pretty(&serde_json::json!({
            "answers": answers,
            "reviews": reviews,
            "wrong_options": wrong_options,
        }))
        .map_err(|e| format!("序列化失败: {e}"))
    }

    #[tool(
        name = "uooc_get_local_bank_questions",
        description = "按课程/题组/题干关键词只读查询本地 UOOC 题库，返回题目选项、标准答案、答案来源与置信度；图片引用会转为本地回环图片代理 URL"
    )]
    pub async fn uooc_get_local_bank_questions(
        &self,
        Parameters(params): Parameters<LocalBankQueryParams>,
    ) -> Result<String, String> {
        let service = service(&self.app)?;
        let qa_db = service.get_qa_db().await?;
        let bank = qa_db.load_all_bank_questions().await?;
        let limit = params.limit.unwrap_or(50).min(200);
        let stem = params.stem.as_deref().map(str::to_lowercase);
        let mut list: Vec<_> = bank
            .into_values()
            .filter(|q| {
                params.cid.as_deref().is_none_or(|cid| q.cid.as_str() == cid)
                    && params.tid.as_deref().is_none_or(|tid| q.tid.as_str() == tid)
                    && stem.as_deref().is_none_or(|needle| {
                        q.stem.as_deref().unwrap_or_default().to_lowercase().contains(needle)
                    })
            })
            .take(limit)
            .collect();
        for q in &mut list {
            if let Some(stem) = &mut q.stem {
                *stem = images::rewrite_markdown_images(stem);
            }
            for opt in q.options.iter_mut().flatten() {
                opt.text = images::rewrite_markdown_images(&opt.text);
            }
            for image in &mut q.images {
                image.url = images::proxy_url(&image.url);
            }
        }
        list.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
        serde_json::to_string_pretty(&list).map_err(|e| format!("序列化失败: {e}"))
    }

    #[tool(
        name = "uooc_search_qa_bank",
        description = "基于题干文本或关键词，通过本地向量嵌入（BGE-small-zh）检索历史题库，匹配标准答案；结果中的图片引用会转为本地回环图片代理 URL"
    )]
    pub async fn uooc_search_qa_bank(
        &self,
        Parameters(params): Parameters<SearchQaParams>,
    ) -> Result<String, String> {
        let service = service(&self.app)?;
        let qa_db = service.get_qa_db().await?;
        let url = params
            .server_url
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| service.snapshot().settings.qa_server_url.clone());
        let api_key = service.qa_api_key_for_server(Some(&url)).await;

        let mut results = szu_uooc::uooc::quiz::qa::search_questions_with_local_embedding(
            qa_db,
            &url,
            api_key.as_deref(),
            &params.query,
            20,
        )
        .await?;
        for item in &mut results {
            item.stem = images::rewrite_markdown_images(&item.stem);
            if let Some(options) = &mut item.options {
                for opt in options {
                    opt.text = images::rewrite_markdown_images(&opt.text);
                }
            }
            for image in &mut item.images {
                image.url = images::proxy_url(&image.url);
            }
        }

        serde_json::to_string_pretty(&results).map_err(|e| format!("序列化失败: {e}"))
    }

    #[tool(
        name = "uooc_prepare_qa",
        description = "按课程 ID 从题库分享服务拉取该课程全部题组并保存到本地题库，再只用本地题库匹配题目答案；返回命中答案、匹配理由、错误选项、统计信息及每题的锁定状态/置信度/辅助证据（matches）"
    )]
    pub async fn uooc_prepare_qa(
        &self,
        Parameters(params): Parameters<PrepareQaParams>,
    ) -> Result<String, String> {
        let service = service(&self.app)?;
        // MCP 无 UI，走 silent 路径（不构造 tauri Channel）。
        let result = service
            .prepare_qa_silent(params.cid, params.questions.unwrap_or_default())
            .await?;
        serde_json::to_string_pretty(&result).map_err(|e| format!("序列化失败: {e}"))
    }

    #[tool(
        name = "uooc_solve_question_with_ai",
        description = "通过应用内进程内 ACP 答题子部件（rig Agent + 内置 web_search/web_fetch 工具）解答试卷题目；可携带题库排除的错误选项与匹配证据；题目 images 会按题目/选项归属注入模型上下文，模型不支持图片或工具时自动降级"
    )]
    pub async fn uooc_solve_question_with_ai(
        &self,
        Parameters(params): Parameters<SolveQuestionParams>,
    ) -> Result<String, String> {
        let service = service(&self.app)?;
        let (answers, reviews) = service
            .solve_paper_ai(
                params.questions,
                params.wrong_options.unwrap_or_default(),
                &params.qa_match_evidence.unwrap_or_default(),
            )
            .await?;
        serde_json::to_string_pretty(&serde_json::json!({
            "answers": answers,
            "reviews": reviews,
        }))
        .map_err(|e| format!("序列化失败: {e}"))
    }

    #[tool(
        name = "uooc_propose_exam_answers",
        description = "提交对指定试卷部分或全部题目的建议答案到确认缓冲区（不直接保存草稿、不提交试卷）。返回与 AI 答题一致的 answers/reviews 及 bufferRevision/changedCount；前端会弹出「应用 Agent 通过 MCP 提交的修改」逐题对比确认，用户应用后才落盘。重复调用按题号增量合并并触发模态框重新渲染。"
    )]
    pub async fn uooc_propose_exam_answers(
        &self,
        Parameters(params): Parameters<ProposeExamAnswersParams>,
    ) -> Result<String, String> {
        if params.answers.is_empty() {
            return Err("建议答案不能为空".to_string());
        }
        let service = service(&self.app)?;
        let paper = service.get_exam_paper(&params.cid, &params.task_id).await?;
        let partial: szu_uooc::uooc::quiz::model::Answers = params.answers.clone();
        szu_uooc::uooc::quiz::model::validate_answers(&paper.questions, &partial, false)?;
        let reviews = params.reviews.unwrap_or_default();
        for review in &reviews {
            if !partial.contains_key(&review.question_id) {
                return Err("判题原因包含未提交答案的题目".to_string());
            }
        }
        let replace_existing = params.replace_existing.unwrap_or(false);
        let (revision, changes, changed_count) = answer_buffer::propose(
            &params.cid,
            &params.task_id,
            params.answers.clone(),
            reviews.clone(),
            replace_existing,
        );
        let _ = self.app.emit(
            answer_buffer::BUFFER_EVENT,
            answer_buffer::BufferEvent {
                cid: params.cid.clone(),
                task_id: params.task_id.clone(),
                revision,
                replace_existing,
                cleared: false,
                changes,
            },
        );
        serde_json::to_string_pretty(&serde_json::json!({
            "answers": params.answers,
            "reviews": reviews,
            "bufferRevision": revision,
            "changedCount": changed_count,
        }))
        .map_err(|e| format!("序列化失败: {e}"))
    }

    #[tool(
        name = "uooc_get_exam_answer_buffer",
        description = "只读查询指定试卷当前待确认的 MCP 建议答案缓冲区；留空 cid 与 task_id 时返回全部缓冲区"
    )]
    pub async fn uooc_get_exam_answer_buffer(
        &self,
        Parameters(params): Parameters<crate::mcp::features::uooc::BufferReadParams>,
    ) -> Result<String, String> {
        let result = match (params.cid, params.task_id) {
            (Some(cid), Some(task_id)) => {
                answer_buffer::get(&cid, &task_id).map(|v| vec![v]).unwrap_or_default()
            }
            _ => answer_buffer::all(),
        };
        serde_json::to_string_pretty(&result).map_err(|e| format!("序列化失败: {e}"))
    }

    #[tool(
        name = "uooc_clear_exam_answer_buffer",
        description = "撤销指定试卷的 MCP 建议答案缓冲区，不影响已保存的答卷"
    )]
    pub async fn uooc_clear_exam_answer_buffer(
        &self,
        Parameters(params): Parameters<ExamPaperParams>,
    ) -> Result<String, String> {
        let cleared = answer_buffer::clear(&params.cid, &params.task_id);
        if cleared {
            let _ = self.app.emit(
                answer_buffer::BUFFER_EVENT,
                answer_buffer::BufferEvent {
                    cid: params.cid.clone(),
                    task_id: params.task_id.clone(),
                    revision: 0,
                    replace_existing: true,
                    cleared: true,
                    changes: vec![],
                },
            );
        }
        Ok(if cleared {
            "已清空 MCP 建议答案缓冲区".to_string()
        } else {
            "缓冲区中没有该试卷的待确认修改".to_string()
        })
    }
}

#[derive(Debug, Deserialize, Serialize, JsonSchema, Default)]
pub(crate) struct BufferReadParams {
    /// 课程 ID（可选）
    pub cid: Option<String>,
    /// 试卷任务 ID（可选）
    pub task_id: Option<String>,
}
