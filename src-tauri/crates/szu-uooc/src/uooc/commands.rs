use super::{
    login,
    model::{Settings, Snapshot, TaskAction},
    service,
};
#[tauri::command]
pub fn subscribe_uooc_state(
    app: tauri::AppHandle,
    channel: tauri::ipc::Channel<super::UoocDeltaEvent>,
) -> Result<(), String> {
    let service = service(&app)?;
    let snapshot = {
        let runtime = service.runtime.lock().unwrap();
        super::Service::visible_snapshot(&runtime)
    };
    let _ = channel.send(super::UoocDeltaEvent::Initial(Box::new(snapshot)));
    service.state_subscribers.subscribe(channel);
    Ok(())
}

#[tauri::command]
pub async fn subscribe_uooc_assessments(
    app: tauri::AppHandle,
    channel: tauri::ipc::Channel<super::UoocAssessmentsEvent>,
) -> Result<(), String> {
    let service = service(&app)?;
    let _ = channel.send(super::UoocAssessmentsEvent::Initial(Box::new(
        service.assessments(),
    )));
    service.assessment_subscribers.subscribe(channel);
    // 挂载时补一次远端数据；随后补齐本地题库缺失的已批改题组。
    service.refresh_assessments().await?;
    let _ = service.ensure_missing_graded_banks().await;
    Ok(())
}

#[tauri::command]
pub async fn refresh_uooc_assessments(app: tauri::AppHandle) -> Result<(), String> {
    let service = service(&app)?;
    service.refresh_assessments().await?;
    let _ = service.ensure_missing_graded_banks().await;
    Ok(())
}

#[tauri::command]
pub async fn uooc_paper_submitted(
    app: tauri::AppHandle,
    cid: String,
    task_id: String,
) -> Result<bool, String> {
    service(&app)?.paper_submitted(&cid, &task_id).await
}

#[tauri::command]
pub fn get_uooc_ai_config(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
) -> Result<super::ai::PrefsView, String> {
    login::local_app_parent(&window)?;
    let service = service(&app)?;
    let prefs = service.ai_prefs.lock().unwrap().clone();
    let selected = szu_ai::store::load(service.credentials.as_ref())?
        .selected()
        .map(|(provider, model)| (provider.clone(), model));
    Ok(prefs.view(selected))
}

#[tauri::command]
pub fn save_uooc_ai_preferences(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    preferences: super::ai::PrefsInput,
) -> Result<super::ai::PrefsView, String> {
    login::local_app_parent(&window)?;
    let service = service(&app)?;
    let mut prefs = service.ai_prefs.lock().unwrap().clone();
    prefs.update(preferences)?;
    let prefs = prefs.normalized();
    prefs.save(service.credentials.as_ref())?;
    *service.ai_prefs.lock().unwrap() = prefs.clone();
    let selected = szu_ai::store::load(service.credentials.as_ref())?
        .selected()
        .map(|(provider, model)| (provider.clone(), model));
    Ok(prefs.view(selected))
}
#[tauri::command]
pub fn save_uooc_quiz_mode(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    cid: String,
    mode: super::quiz::model::Mode,
) -> Result<Snapshot, String> {
    login::local_parent(&window)?;
    let service = service(&app)?;
    service.quiz_policy(cid, mode)?;
    Ok(service.snapshot())
}
#[tauri::command]
pub fn save_uooc_quiz_answers(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    cid: String,
    revision: u64,
    answers: super::quiz::model::Answers,
) -> Result<Snapshot, String> {
    login::local_parent(&window)?;
    let service = service(&app)?;
    service.quiz_edit(cid, revision, answers)?;
    Ok(service.snapshot())
}
#[tauri::command]
pub async fn control_uooc_quiz(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    cid: String,
    revision: u64,
    action: super::quiz::Action,
) -> Result<Snapshot, String> {
    login::local_parent(&window)?;
    let service = service(&app)?;
    service.quiz_action(cid, revision, action).await?;
    Ok(service.snapshot())
}
#[tauri::command]
pub async fn open_uooc_quiz_portal(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    cid: String,
) -> Result<(), String> {
    service(&app)?.quiz_portal(window, cid).await
}

#[tauri::command]
pub fn get_uooc_snapshot(app: tauri::AppHandle) -> Result<Snapshot, String> {
    Ok(service(&app)?.snapshot())
}

#[tauri::command]
pub async fn refresh_uooc_session(app: tauri::AppHandle) -> Result<Snapshot, String> {
    let service = service(&app)?;
    service.refresh().await?;
    Ok(service.snapshot())
}

#[tauri::command]
pub async fn open_uooc_login(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
) -> Result<(), String> {
    login::open(service(&app)?, window).await
}

#[tauri::command]
pub async fn login_uooc_with_cookies(
    raw: String,
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
) -> Result<Snapshot, String> {
    login::login_with_cookies(super::service(&app)?, window, raw).await
}

#[tauri::command]
pub async fn logout_uooc(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
) -> Result<(), String> {
    login::logout(service(&app)?, window).await
}

#[tauri::command]
pub fn save_uooc_settings(
    app: tauri::AppHandle,
    settings: Settings,
) -> Result<Snapshot, String> {
    let service = service(&app)?;
    service.set_settings(settings)?;
    Ok(service.snapshot())
}

#[tauri::command]
pub fn start_uooc_courses(
    app: tauri::AppHandle,
    course_ids: Vec<String>,
) -> Result<Snapshot, String> {
    let service = service(&app)?;
    service.start(course_ids)?;
    Ok(service.snapshot())
}

#[tauri::command]
pub fn control_uooc_tasks(
    app: tauri::AppHandle,
    course_ids: Vec<String>,
    action: TaskAction,
) -> Result<Snapshot, String> {
    let service = service(&app)?;
    service.control(course_ids, action)?;
    Ok(service.snapshot())
}

#[tauri::command]
pub async fn refresh_uooc_progress(
    app: tauri::AppHandle,
    course_ids: Vec<String>,
) -> Result<Snapshot, String> {
    let service = service(&app)?;
    let ids = service
        .snapshot()
        .courses
        .into_iter()
        .filter(|c| course_ids.is_empty() || course_ids.contains(&c.id))
        .map(|c| c.id)
        .collect();
    service.refresh_progress(ids, false).await;
    Ok(service.snapshot())
}
#[tauri::command]
pub fn start_uooc_checkin(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    course_ids: Vec<String>,
) -> Result<Snapshot, String> {
    login::local_parent(&window)?;
    let service = service(&app)?;
    service.enqueue_checkins(course_ids, super::checkin::CheckinSource::Manual)?;
    Ok(service.snapshot())
}
#[tauri::command]
pub fn cancel_uooc_checkin(
    app: tauri::AppHandle,
    course_ids: Vec<String>,
) -> Result<Snapshot, String> {
    let service = service(&app)?;
    service.cancel_checkins(course_ids);
    Ok(service.snapshot())
}

#[tauri::command]
pub async fn start_uooc_discussion(
    app: tauri::AppHandle,
    course_id: String,
) -> Result<Snapshot, String> {
    let service = service(&app)?;
    service.start_discussion_once(&course_id).await?;
    Ok(service.snapshot())
}

#[tauri::command]
pub async fn get_uooc_embedding_status(
    app: tauri::AppHandle,
) -> Result<super::quiz::qa::EmbeddingModelStatus, String> {
    let service = service(&app)?;
    let qa_db = service.get_qa_db().await?;
    Ok(super::quiz::qa::get_vector_status(qa_db).await)
}

#[tauri::command]
pub async fn download_uooc_qa_vectors(
    app: tauri::AppHandle,
    server_url: Option<String>,
) -> Result<super::quiz::qa::EmbeddingModelStatus, String> {
    let service = service(&app)?;
    let qa_db = service.get_qa_db().await?;
    let url = server_url
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| service.snapshot().settings.qa_server_url.clone());
    let api_key = service.qa_api_key_for_server(Some(&url)).await;
    let cids: Vec<String> = service
        .snapshot()
        .courses
        .into_iter()
        .map(|c| c.id)
        .collect();
    let result =
        super::quiz::qa::download_qa_vectors(qa_db, &url, api_key.as_deref(), &cids).await?;
    szu_core::settings_sync_signal::mark_dirty(szu_core::settings_sync_items::UOOC_QA_BANK);
    Ok(result)
}

#[tauri::command]
pub async fn search_uooc_qa_questions(
    app: tauri::AppHandle,
    query: String,
    server_url: Option<String>,
) -> Result<Vec<super::quiz::qa::QaSearchResultItem>, String> {
    let service = service(&app)?;
    let qa_db = service.get_qa_db().await?;
    let url = server_url
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| service.snapshot().settings.qa_server_url.clone());
    let api_key = service.qa_api_key_for_server(Some(&url)).await;
    super::quiz::qa::search_questions_with_local_embedding(
        qa_db,
        &url,
        api_key.as_deref(),
        &query,
        20,
    )
    .await
}

#[tauri::command]
pub async fn list_uooc_exams(
    app: tauri::AppHandle,
    cid: Option<String>,
) -> Result<Vec<super::model::ExamTask>, String> {
    let service = service(&app)?;
    service.list_exams(cid.as_deref()).await
}

#[tauri::command]
pub async fn get_uooc_exam_paper(
    app: tauri::AppHandle,
    cid: String,
    task_id: String,
) -> Result<super::model::ExamPaper, String> {
    let service = service(&app)?;
    service.get_exam_paper(&cid, &task_id).await
}

#[tauri::command]
pub async fn save_uooc_exam_draft(
    app: tauri::AppHandle,
    cid: String,
    task_id: String,
    answers: super::quiz::model::Answers,
    questions: Vec<super::quiz::model::Question>,
) -> Result<(), String> {
    let service = service(&app)?;
    service.save_exam_draft(&cid, &task_id, answers, questions).await
}

#[tauri::command]
pub async fn submit_uooc_exam(
    app: tauri::AppHandle,
    cid: String,
    task_id: String,
    answers: super::quiz::model::Answers,
    questions: Vec<super::quiz::model::Question>,
) -> Result<String, String> {
    let service = service(&app)?;
    let result = service.submit_exam(&cid, &task_id, answers, questions).await?;
    szu_core::settings_sync_signal::mark_dirty(szu_core::settings_sync_items::UOOC_QA_BANK);
    Ok(result)
}

#[tauri::command]
pub async fn heartbeat_uooc_exam(
    app: tauri::AppHandle,
    cid: String,
    task_id: String,
) -> Result<bool, String> {
    let service = service(&app)?;
    service.heartbeat_exam(&cid, &task_id).await
}

/// 考试心跳由后端持有，前端打开试卷时 start、关闭/提交时 stop。
#[tauri::command]
pub fn start_uooc_exam_heartbeat(
    app: tauri::AppHandle,
    cid: String,
    task_id: String,
) -> Result<(), String> {
    let service = service(&app)?;
    let key = format!("{cid}:{task_id}");
    let token = tokio_util::sync::CancellationToken::new();
    {
        let mut map = service.exam_heartbeats.lock().unwrap();
        if let Some(old) = map.insert(key.clone(), token.clone()) {
            old.cancel();
        }
    }
    let task = token.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            if task.is_cancelled() {
                break;
            }
            let _ = service.heartbeat_exam(&cid, &task_id).await;
            tokio::select! {
                _ = task.cancelled() => break,
                _ = tokio::time::sleep(std::time::Duration::from_secs(30)) => {}
            }
        }
        service.exam_heartbeats.lock().unwrap().remove(&key);
    });
    Ok(())
}

#[tauri::command]
pub fn stop_uooc_exam_heartbeat(
    app: tauri::AppHandle,
    cid: String,
    task_id: String,
) -> Result<(), String> {
    let service = service(&app)?;
    if let Some(token) = service
        .exam_heartbeats
        .lock()
        .unwrap()
        .remove(&format!("{cid}:{task_id}"))
    {
        token.cancel();
    }
    Ok(())
}

#[tauri::command]
pub async fn sync_uooc_qa_bank(
    app: tauri::AppHandle,
    server_url: Option<String>,
) -> Result<usize, String> {
    let service = service(&app)?;
    let qa_db = service.get_qa_db().await?;
    let url = server_url
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| service.snapshot().settings.qa_server_url.clone());
    let api_key = service.qa_api_key_for_server(Some(&url)).await;
    let result = super::quiz::qa::sync_missing_to_server(
        qa_db,
        &url,
        api_key.as_deref(),
        None,
        None,
        false,
        Some(&service),
    )
    .await?;
    szu_core::settings_sync_signal::mark_dirty(szu_core::settings_sync_items::UOOC_QA_BANK);
    Ok(result)
}

#[tauri::command]
pub async fn get_uooc_qa_account_status(
    app: tauri::AppHandle,
    server_url: Option<String>,
) -> Result<super::quiz::qa::QaAccountStatus, String> {
    let service = service(&app)?;
    let url = server_url
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| service.snapshot().settings.qa_server_url.clone());
    let api_key = service.qa_api_key_for_server(Some(&url)).await;
    super::quiz::qa::get_qa_account_status(&url, api_key.as_deref()).await
}

#[tauri::command]
pub fn save_uooc_qa_api_key(app: tauri::AppHandle, api_key: String) -> Result<(), String> {
    let service = service(&app)?;
    service.save_qa_api_key(api_key)
}

#[tauri::command]
pub fn reset_uooc_qa_api_key(app: tauri::AppHandle) -> Result<(), String> {
    let service = service(&app)?;
    service.reset_qa_api_key()
}

#[tauri::command]
pub async fn start_uooc_qa_device_auth(
    app: tauri::AppHandle,
    server_url: Option<String>,
) -> Result<super::quiz::qa::QaDeviceCodeResponse, String> {
    let service = service(&app)?;
    let url = server_url
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| service.snapshot().settings.qa_server_url.clone());
    super::quiz::qa::request_device_code(&url).await
}

#[tauri::command]
pub async fn poll_uooc_qa_device_auth(
    app: tauri::AppHandle,
    device_code: String,
    server_url: Option<String>,
) -> Result<super::quiz::qa::QaDeviceTokenPollResult, String> {
    let service = service(&app)?;
    let url = server_url
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| service.snapshot().settings.qa_server_url.clone());
    let res = super::quiz::qa::poll_device_token(&url, &device_code).await?;
    if res.status == "success" {
        if let Some(key) = &res.api_key {
            let _ = service.save_qa_api_key(key.clone());
        }
    }
    Ok(res)
}

/// 设备码授权由后端按服务端 interval 轮询，前端只收 Channel。
#[tauri::command]
pub async fn watch_uooc_qa_device_auth(
    app: tauri::AppHandle,
    device_code: String,
    interval: Option<u64>,
    server_url: Option<String>,
    on_event: tauri::ipc::Channel<super::quiz::qa::QaDeviceTokenPollResult>,
) -> Result<(), String> {
    let service = service(&app)?;
    let url = server_url
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| service.snapshot().settings.qa_server_url.clone());
    let delay = std::time::Duration::from_secs(interval.unwrap_or(5).max(1));
    loop {
        tokio::time::sleep(delay).await;
        let res = super::quiz::qa::poll_device_token(&url, &device_code).await?;
        let done = res.status != "pending";
        if res.status == "success" {
            if let Some(key) = &res.api_key {
                let _ = service.save_qa_api_key(key.clone());
            }
        }
        if on_event.send(res).is_err() || done {
            return Ok(());
        }
    }
}

#[tauri::command]
pub async fn upload_all_uooc_qa_bank(
    app: tauri::AppHandle,
    server_url: Option<String>,
) -> Result<usize, String> {
    let service = service(&app)?;
    let qa_db = service.get_qa_db().await?;
    let url = server_url
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| service.snapshot().settings.qa_server_url.clone());
    let api_key = service.qa_api_key_for_server(Some(&url)).await;
    let result =
        super::quiz::qa::upload_all_local_bank(qa_db, &url, api_key.as_deref(), Some(&service))
            .await?;
    szu_core::settings_sync_signal::mark_dirty(szu_core::settings_sync_items::UOOC_QA_BANK);
    Ok(result)
}

#[tauri::command]
pub async fn fetch_uooc_completed_quiz(
    app: tauri::AppHandle,
    cid: String,
    task_id: Option<String>,
    resource_id: Option<String>,
) -> Result<Snapshot, String> {
    let service = service(&app)?;
    service
        .fetch_completed_quiz(&cid, task_id.as_deref(), resource_id.as_deref())
        .await?;
    szu_core::settings_sync_signal::mark_dirty(szu_core::settings_sync_items::UOOC_QA_BANK);
    Ok(service.snapshot())
}

#[tauri::command]
pub async fn get_uooc_local_bank_count(app: tauri::AppHandle) -> Result<usize, String> {
    let service = service(&app)?;
    let qa_db = service.get_qa_db().await?;
    qa_db.count_questions().await
}

#[tauri::command]
pub async fn get_uooc_local_bank_questions(
    app: tauri::AppHandle,
) -> Result<Vec<super::quiz::qa::LocalBankQuestion>, String> {
    let service = service(&app)?;
    let qa_db = service.get_qa_db().await?;
    let bank = qa_db.load_all_bank_questions().await?;
    let courses = {
        let r = service.runtime.lock().unwrap();
        r.snapshot.courses.clone()
    };
    let mut list: Vec<_> = bank.into_values().collect();
    for q in &mut list {
        if q.course_name.is_none() {
            if let Some(c) = courses.iter().find(|c| c.id == q.cid) {
                q.course_name = Some(c.title.clone());
            }
        }
    }
    list.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms));
    Ok(list)
}

#[tauri::command]
pub async fn list_uooc_quizzes(
    app: tauri::AppHandle,
    cid: Option<String>,
) -> Result<Vec<super::model::HomeworkTask>, String> {
    let service = service(&app)?;
    service.list_quizzes(cid.as_deref()).await
}

#[tauri::command]
pub async fn list_uooc_homeworks(
    app: tauri::AppHandle,
    cid: Option<String>,
) -> Result<Vec<super::model::HomeworkTask>, String> {
    let service = service(&app)?;
    service.list_homeworks(cid.as_deref()).await
}

#[tauri::command]
pub async fn get_uooc_eval_list(
    app: tauri::AppHandle,
    cid: Option<String>,
) -> Result<Vec<super::model::PeerEvalTask>, String> {
    let service = service(&app)?;
    service.list_evals(cid.as_deref()).await
}

#[tauri::command]
pub async fn submit_uooc_eval(
    app: tauri::AppHandle,
    cid: String,
    tid: String,
    eval_id: String,
    score: f64,
    comments: String,
) -> Result<String, String> {
    let service = service(&app)?;
    service.submit_eval(&cid, &tid, &eval_id, score, &comments).await
}

#[tauri::command]
pub async fn generate_uooc_subjective(
    app: tauri::AppHandle,
    stem: Option<String>,
    question: Option<super::quiz::model::Question>,
    context: Option<String>,
    reference_examples: Option<Vec<super::ai::ReferenceExample>>,
) -> Result<String, String> {
    let service = service(&app)?;
    let (actual_stem, images) = if let Some(s) = stem.filter(|s| !s.trim().is_empty()) {
        (
            s,
            question.map(|q| q.images).unwrap_or_default(),
        )
    } else if let Some(q) = question {
        (q.text, q.images)
    } else {
        return Err("缺少题目题干 (stem 或 question)".to_string());
    };
    service
        .generate_subjective(
            &actual_stem,
            context.as_deref(),
            reference_examples.unwrap_or_default(),
            &images,
        )
        .await
}

#[tauri::command]
pub async fn open_uooc_task_portal(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    task_id: String,
) -> Result<(), String> {
    let service = service(&app)?;
    service.task_portal(window, task_id).await
}

#[tauri::command]
pub async fn match_uooc_paper_qa(
    app: tauri::AppHandle,
    questions: Vec<super::quiz::model::Question>,
) -> Result<(super::quiz::model::Answers, Vec<super::quiz::model::Review>), String> {
    let service = service(&app)?;
    service.match_paper_qa(questions).await
}

/// 只读查询题库对指定题目的匹配结果（标准答案、判定说明与排除选项），
/// 不落库、不改运行状态。用于已提交试卷的成绩差异展示。
#[tauri::command]
pub async fn get_uooc_qa_reviews_for_questions(
    app: tauri::AppHandle,
    questions: Vec<super::quiz::model::Question>,
) -> Result<
    (
        super::quiz::model::Answers,
        Vec<super::quiz::model::Review>,
        super::quiz::model::Answers,
    ),
    String,
> {
    let service = service(&app)?;
    service.qa_reviews_for_questions(questions).await
}

#[tauri::command]
pub async fn prepare_uooc_paper_qa(
    app: tauri::AppHandle,
    cid: String,
    questions: Option<Vec<super::quiz::model::Question>>,
    on_progress: tauri::ipc::Channel<super::model::QaPrepareProgress>,
) -> Result<super::model::QaPrepareResult, String> {
    let service = service(&app)?;
    service
        .prepare_qa(cid, questions.unwrap_or_default(), on_progress)
        .await
}

#[tauri::command]
pub async fn solve_uooc_paper_ai(
    app: tauri::AppHandle,
    questions: Vec<super::quiz::model::Question>,
    wrong_options: Option<std::collections::BTreeMap<String, Vec<String>>>,
    on_event: tauri::ipc::Channel<super::quiz::model::AiSessionEntry>,
    qa_match_evidence: Option<Vec<super::quiz::model::QaMatchEvidence>>,
) -> Result<(super::quiz::model::Answers, Vec<super::quiz::model::Review>), String> {
    let service = service(&app)?;
    service
        .solve_paper_ai_with_channel(
            questions,
            wrong_options.unwrap_or_default(),
            Some(on_event),
            qa_match_evidence.as_deref().unwrap_or_default(),
        )
        .await
}

#[tauri::command]
pub async fn get_uooc_course_title(
    app: tauri::AppHandle,
    cid: String,
) -> Result<String, String> {
    let service = service(&app)?;
    // 1. From snapshot courses
    {
        let r = service.runtime.lock().unwrap();
        if let Some(c) = r.snapshot.courses.iter().find(|c| c.id == cid) {
            return Ok(c.title.clone());
        }
    }
    // 2. Query via UOOC client
    let client = service.client();
    let cancel = tokio_util::sync::CancellationToken::new();
    if let Ok(courses) = client.courses(&cancel).await {
        if let Some(c) = courses.iter().find(|c| c.id == cid) {
            return Ok(c.title.clone());
        }
    }
    Ok(format!("课程 {cid}"))
}

#[tauri::command]
pub async fn build_uooc_local_bank(
    app: tauri::AppHandle,
    on_progress: tauri::ipc::Channel<super::model::BankRebuildProgress>,
) -> Result<usize, String> {
    let service = service(&app)?;
    let result = service.build_local_bank_with_channel(Some(on_progress)).await?;
    szu_core::settings_sync_signal::mark_dirty(szu_core::settings_sync_items::UOOC_QA_BANK);
    Ok(result)
}

/// 题库自动同步/构建计划（下次时间与间隔），供题库页展示。
#[tauri::command]
pub fn get_uooc_bank_sync_schedule(
    app: tauri::AppHandle,
) -> Result<super::model::BankSyncSchedule, String> {
    Ok(service(&app)?.bank_sync_schedule())
}

/// 补齐本地题库中缺失的「已批改/已完成」题组（后台增量建库并同步 uooc-qa-share）。
/// 返回本次调度的题组数量；不做全量重建。
#[tauri::command]
pub async fn ensure_uooc_bank_groups(app: tauri::AppHandle) -> Result<usize, String> {
    let service = service(&app)?;
    // 先刷新考试/作业列表，确保能发现新近批改的题组，再做增量补齐。
    service.refresh_assessments().await?;
    let scheduled = service.ensure_missing_graded_banks().await?;
    if scheduled > 0 {
        szu_core::settings_sync_signal::mark_dirty(szu_core::settings_sync_items::UOOC_QA_BANK);
    }
    Ok(scheduled)
}

#[tauri::command]
pub async fn clear_uooc_local_bank(app: tauri::AppHandle) -> Result<usize, String> {
    let service = service(&app)?;
    let count = if let Ok(qa_db) = service.get_qa_db().await {
        qa_db.clear_all_questions().await.unwrap_or(0)
    } else {
        0
    };
    crate::uooc::migrations::cleanup_legacy_uooc_files(&service.path);
    service.log_debug("bank", format!("已清空本地题库（共 {count} 道题目）"));
    Ok(count)
}

#[tauri::command]
pub async fn uooc_qa_http_request(
    request: super::quiz::qa::QaHttpRequest,
) -> Result<super::quiz::qa::QaHttpResponse, String> {
    super::quiz::qa::execute_qa_http_request(request).await
}




/// 把已提交/已批改试卷中用户本人作答打包分享到 uooc-qa-share 隔离区，返回分享链接。
#[tauri::command]
pub async fn share_uooc_own_answers(
    app: tauri::AppHandle,
    cid: String,
    task_id: String,
) -> Result<String, String> {
    let service = service(&app)?;
    service.share_own_answers(&cid, &task_id).await
}

/// 以当前 UOOC 会话打开独立官方网页窗口（注入返回按钮，Android 可快速退出）。
#[tauri::command]
pub async fn open_uooc_official_site(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
) -> Result<(), String> {
    let service = service(&app)?;
    service.open_official_site(window).await
}
