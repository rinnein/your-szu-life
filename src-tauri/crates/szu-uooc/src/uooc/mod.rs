mod ai;
pub mod checkin;
mod client;
pub mod commands;
pub mod db;
mod discussion;
mod duration;
mod login;
mod media;
pub mod model;
mod persistence;
mod platform;
mod progress;
pub mod quiz;
pub mod migrations;
pub mod share;
mod runner;
mod session;
mod user_agent;

use serde::Serialize;
use serde_json::{json, Value};

use szu_core::storage::SharedCredentialStore;
use client::{Client, Error};
use duration::DurationCache;
use model::*;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock, RwLock,
    },
    time::Duration,
};
use tauri::{Emitter, Manager};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

pub struct UoocStore {
    credentials: SharedCredentialStore,
    service: OnceLock<Arc<Service>>,
}
impl UoocStore {
    pub fn new(credentials: SharedCredentialStore) -> Self {
        Self {
            credentials,
            service: OnceLock::new(),
        }
    }
}
pub struct Runtime {
    snapshot: Snapshot,
    workers: HashMap<String, (u64, CancellationToken)>,
    epoch: u64,
    session_cancel: CancellationToken,
    login: Option<login::Attempt>,
    background_generation: u64,
    background_active: bool,
    checkins: checkin::Checkins,
    quiz_windows: HashMap<String, PortalTarget>,
    discussion: DiscussionStoreState,
    qa_api_key: Option<String>,
    initial_qa_bootstrapped_accounts: HashSet<String>,
    last_saved: Option<String>,
    /// 启动时读取本地状态失败：在用户解决问题前不允许把默认状态写回磁盘，
    /// 否则一次读取失败就会永久覆盖真实数据。
    persistence_blocked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortalKind {
    Quiz,
    Task,
}

/// 官网答卷页注入的桥接脚本（页面就绪后包装提交按钮，回传作答并触发官网端存草稿）。
const PORTAL_BRIDGE: &str = include_str!("portal_bridge.js");
const OFFICIAL_HOME: &str = "https://www.uooc.net.cn/home";

#[cfg(not(target_os = "android"))]
fn desktop_browser<'a>(
    builder: tauri::WebviewWindowBuilder<'a, tauri::Wry, tauri::AppHandle>,
    app: &tauri::AppHandle,
    label: &str,
) -> tauri::WebviewWindowBuilder<'a, tauri::Wry, tauri::AppHandle> {
    szu_core::official_browser::desktop_browser(builder.user_agent(user_agent::DESKTOP), app, label)
}

/// 已经打开、需要在用户提交后自动关闭的官网试卷/任务窗口。
#[derive(Clone)]
pub struct PortalTarget {
    pub epoch: u64,
    pub account: String,
    pub cid: String,
    pub task_id: String,
    pub kind: PortalKind,
    /// 打开窗口时该任务是否已经提交。已提交说明是「查看答卷」而非「去提交」，
    /// 此时不能轮询/自动关闭，否则用户刚打开官网窗口就会被立即关掉。
    pub already_submitted: bool,
    /// 离开试卷页的 URL 检查只允许触发一次，避免重复关闭窗口。
    url_check_fired: Arc<AtomicBool>,
}

impl PortalTarget {
    fn new(epoch: u64, account: String, cid: String, task_id: String, kind: PortalKind) -> Self {
        Self {
            epoch,
            account,
            cid,
            task_id,
            kind,
            already_submitted: false,
            url_check_fired: Arc::new(AtomicBool::new(false)),
        }
    }
}

pub struct Service {
    app: Option<tauri::AppHandle>,
    credentials: SharedCredentialStore,
    path: PathBuf,
    state_db: db::UoocStateDatabase,
    runtime: Mutex<Runtime>,
    client: RwLock<Arc<Client>>,
    refresh_lock: tokio::sync::Mutex<()>,
    permits: RwLock<Arc<Semaphore>>,
    durations: DurationCache,
    progress_requests: progress::ProgressRequests,
    native_session: Arc<tokio::sync::Mutex<()>>,
    ai_prefs: Mutex<ai::Prefs>,
    ai_permits: Semaphore,
    discussion_lock: tokio::sync::Mutex<()>,
    pub bank_building: Arc<tokio::sync::Mutex<()>>,
    /// 正在后台增量建库的题组（"cid:tid"），避免刷新与打开试卷重复触发上传。
    bank_task_inflight: Mutex<std::collections::HashSet<String>>,
    /// 定时增量建库是否已有工作线程在跑：串行执行，避免一次性并发打爆官网/题库服务。
    bank_sync_running: std::sync::atomic::AtomicBool,
    /// 本次会话中「已尝试但未解析出答案」的题组（epoch, keys），避免每个刷新周期反复重试。
    bank_no_answer: Mutex<(u64, std::collections::HashSet<String>)>,
    /// 题库周期同步：上次启动时间与当前档位间隔，供题库页展示「下次自动同步」。
    bank_sync_last_ms: std::sync::atomic::AtomicI64,
    bank_sync_interval_sec: std::sync::atomic::AtomicU64,
    pub qa_db: tokio::sync::OnceCell<quiz::db::QaDatabase>,
    bank_channel: Mutex<Option<tauri::ipc::Channel<model::BankRebuildProgress>>>,
    ai_channel: Mutex<Option<tauri::ipc::Channel<quiz::model::AiSessionEntry>>>,
    pub state_subscribers: szu_core::ipc_channel::SubscriberPool<UoocDeltaEvent>,
    /// 上次广播的状态签名（不含 revision），避免无变化时反复推整份快照。
    last_broadcast: Mutex<Option<String>>,
    assessments: Mutex<Assessments>,
    assessments_lock: tokio::sync::Mutex<()>,
    pub assessment_subscribers: szu_core::ipc_channel::SubscriberPool<UoocAssessmentsEvent>,
    exam_heartbeats: Mutex<HashMap<String, CancellationToken>>,
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum UoocDeltaEvent {
    Initial(Box<model::Snapshot>),
    Snapshot(Box<model::Snapshot>),
}

/// 考试与作业列表来自远端课程接口。前端不再轮询这些接口，
/// 由后端缓存后经 Channel 推送变更。
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Assessments {
    pub exams: Vec<ExamTask>,
    pub homeworks: Vec<HomeworkTask>,
    /// 是否已经成功拉取过一次完整列表。重启后内存列表为空但会话可能仍是 Ready，
    /// 不能把空列表当作「全部考试/作业都已关闭」。
    #[serde(skip)]
    pub loaded: bool,
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum UoocAssessmentsEvent {
    Initial(Box<Assessments>),
    Snapshot(Box<Assessments>),
}
impl Service {
    fn new(
        app: Option<tauri::AppHandle>,
        credentials: SharedCredentialStore,
        root: PathBuf,
    ) -> Result<Arc<Self>, String> {
        let state_db = db::UoocStateDatabase::open(&root.join("state.sqlite"))?;
        let mut message = String::new();
        let mut persistence_blocked = false;
        let mut saved = match state_db.load() {
            Ok(saved) => saved,
            Err(error) => {
                message = error;
                persistence_blocked = true;
                None
            }
        }
        .unwrap_or_default();
        let saved_settings = saved.settings.clone();
        quiz::restore_media(&mut saved.quizzes, &root);
        if saved.settings.validate().is_err() {
            saved.settings = Settings::default();
        }
        for task in &mut saved.tasks {
            task.generation = task.generation.saturating_add(1);
            if task.desired_running {
                task.status = TaskStatus::AwaitingLogin;
                task.message = "等待启动登录检查后恢复".into();
            }
        }
        let raw = match credentials.load_uooc_session() {
            Ok(raw) => raw,
            Err(_) => {
                message = "无法读取 UOOC 安全存储，请重新登录".into();
                None
            }
        };
        let jar = match session::load(raw.as_deref()) {
            Ok(jar) => jar,
            Err(error) => {
                message = error;
                session::load(None)?
            }
        };
        // 启动时触发一次全局 AI 配置迁移：旧 fixed.uooc.ai 的 main/jev 会被
        // 转成新 provider 并清掉，避免旧 Jev 密钥继续留在凭据库里。
        if let Err(error) = szu_ai::store::load(credentials.as_ref()) {
            log::warn!("迁移全局 AI 配置失败: {error}");
        }
        let ai_prefs = ai::Prefs::load(credentials.as_ref());
        Ok(Arc::new(Self {
            app,
            credentials,
            durations: DurationCache::new(root.join("quiz_qa_bank.db")),
            path: root,
            state_db,
            progress_requests: progress::ProgressRequests::default(),
            native_session: Arc::new(tokio::sync::Mutex::new(())),
            ai_prefs: Mutex::new(ai_prefs),
            ai_permits: Semaphore::new(2),
            discussion_lock: tokio::sync::Mutex::new(()),
            bank_building: Arc::new(tokio::sync::Mutex::new(())),
            bank_task_inflight: Mutex::new(std::collections::HashSet::new()),
            bank_sync_running: std::sync::atomic::AtomicBool::new(false),
            bank_no_answer: Mutex::new((0, std::collections::HashSet::new())),
            bank_sync_last_ms: std::sync::atomic::AtomicI64::new(now_ms()),
            bank_sync_interval_sec: std::sync::atomic::AtomicU64::new(0),
            qa_db: tokio::sync::OnceCell::new(),
            bank_channel: Mutex::new(None),
            ai_channel: Mutex::new(None),
            state_subscribers: szu_core::ipc_channel::SubscriberPool::new(),
            last_broadcast: Mutex::new(None),
            assessments: Mutex::new(Assessments::default()),
            assessments_lock: tokio::sync::Mutex::new(()),
            assessment_subscribers: szu_core::ipc_channel::SubscriberPool::new(),
            exam_heartbeats: Mutex::new(HashMap::new()),
            permits: RwLock::new(Arc::new(Semaphore::new(saved.settings.concurrency))),
            client: RwLock::new(Arc::new(Client::new(jar)?)),
            refresh_lock: tokio::sync::Mutex::new(()),
            runtime: Mutex::new(Runtime {
                snapshot: Snapshot {
                    settings: saved_settings.clone(),
                    tasks: saved.tasks,
                    quizzes: saved.quizzes,
                    discussions: saved.discussion.courses.clone(),
                    discussion_cooldown_until_ms: saved
                        .discussion
                        .last_sent_at_ms
                        .and_then(|at| discussion::cooldown_until(Some(at), &saved_settings)),
                    message,
                    ..Snapshot::default()
                },
                workers: HashMap::new(),
                epoch: 0,
                session_cancel: CancellationToken::new(),
                login: None,
                background_generation: 0,
                background_active: false,
                checkins: checkin::Checkins::default(),
                quiz_windows: HashMap::new(),
                discussion: saved.discussion,
                qa_api_key: saved.qa_api_key,
                initial_qa_bootstrapped_accounts: saved.initial_qa_bootstrapped_accounts,
                last_saved: None,
                persistence_blocked,
            }),
        }))
    }
    pub fn snapshot(&self) -> Snapshot {
        Self::visible_snapshot(&self.runtime.lock().unwrap())
    }
    pub fn assessments(&self) -> Assessments {
        self.assessments.lock().unwrap().clone()
    }
    fn publish_assessments(&self, next: Assessments) {
        {
            let mut current = self.assessments.lock().unwrap();
            if *current == next {
                return;
            }
            *current = next.clone();
        }
        self.assessment_subscribers
            .broadcast(&UoocAssessmentsEvent::Snapshot(Box::new(next)));
    }
    pub async fn refresh_assessments(&self) -> Result<(), String> {
        // 同一时刻只允许一个刷新在跑，避免首页与考试/作业面板同时触发重复请求。
        let _guard = self.assessments_lock.lock().await;
        if self.snapshot().session != SessionStatus::Ready {
            return Ok(());
        }
        let exams = self.list_exams(None).await?;
        let homeworks = self.list_homeworks(None).await?;
        self.publish_assessments(Assessments {
            exams,
            homeworks,
            loaded: true,
        });
        Ok(())
    }
    fn visible_snapshot(runtime: &Runtime) -> Snapshot {
        let mut snapshot = runtime.snapshot.clone();
        // 启动时 user 还没恢复，不能因此把已经持久化的测验状态全部过滤掉；
        // 只有确认了当前账号后才按账号过滤（切换账号后自然会刷新）。
        if let Some(account) = snapshot.user.as_ref().map(|user| user.id.as_str()) {
            snapshot.quizzes.retain(|_, q| q.account_id == account);
        }
        snapshot.discussions = runtime.discussion.courses.clone();
        snapshot.discussion_cooldown_until_ms = runtime
            .discussion
            .last_sent_at_ms
            .and_then(|at| discussion::cooldown_until(Some(at), &runtime.snapshot.settings));
        snapshot
    }
    fn publish(&self, runtime: &mut Runtime) {
        if runtime.snapshot.logs.len() > 200 {
            runtime
                .snapshot
                .logs
                .drain(..runtime.snapshot.logs.len() - 200);
        }
        let saved_res =
            quiz::saved(&runtime.snapshot.quizzes, &self.path).map(|quizzes| SavedState {
                settings: runtime.snapshot.settings.clone(),
                tasks: runtime.snapshot.tasks.clone(),
                quizzes,
                discussion: runtime.discussion.clone(),
                qa_api_key: runtime.qa_api_key.clone(),
                initial_qa_bootstrapped_accounts: runtime
                    .initial_qa_bootstrapped_accounts
                    .clone(),
            });
        match saved_res {
            Ok(saved) => match serde_json::to_string(&saved) {
                Ok(signature) => {
                    if runtime.persistence_blocked {
                        // 启动时没读出旧状态：此时内存里是默认值，写回会覆盖真实数据。
                        // 保持只读，直到用户修复本地数据库后重启。
                    } else if runtime.last_saved.as_ref() != Some(&signature) {
                        if let Err(error) = self.state_db.save(&saved) {
                            runtime.snapshot.message = error;
                        } else {
                            runtime.last_saved = Some(signature);
                        }
                    }
                }
                Err(_) => runtime.snapshot.message = "UOOC 数据序列化失败".into(),
            },
            Err(error) => {
                runtime.snapshot.message = error;
            }
        }
        if let Some(app) = &self.app {
            let stale: Vec<_> = runtime
                .quiz_windows
                .iter()
                .filter(|(_, target)| {
                    target.epoch != runtime.epoch
                        || runtime.snapshot.session != SessionStatus::Ready
                })
                .map(|(label, _)| label.clone())
                .collect();
            for label in stale {
                runtime.quiz_windows.remove(&label);
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Some(w) = app.get_webview_window(&label) {
                        let _ = w.destroy();
                    }
                });
            }
        }
        // 内容没变时不递增 revision、不推整份快照；后台进度轮询是主要受益者。
        let mut probe = Self::visible_snapshot(runtime);
        probe.revision = 0;
        let signature = serde_json::to_string(&probe).unwrap_or_default();
        {
            let mut last = self.last_broadcast.lock().unwrap();
            if last.as_deref() == Some(signature.as_str()) {
                return;
            }
            *last = Some(signature);
        }
        runtime.snapshot.revision = runtime.snapshot.revision.saturating_add(1);
        if let Some(app) = &self.app {
            let snapshot = Self::visible_snapshot(runtime);
            self.state_subscribers.broadcast(&UoocDeltaEvent::Snapshot(Box::new(snapshot.clone())));
            let _ = app.emit("uooc-state-changed", snapshot);
        }
    }
    pub fn emit_bank_progress(&self, progress: &model::BankRebuildProgress) {
        if let Some(ref ch) = *self.bank_channel.lock().unwrap() {
            let _ = ch.send(progress.clone());
        }
        if let Some(app) = &self.app {
            let _ = app.emit("uooc-bank-rebuild-progress", progress);
        }
    }
    pub fn emit_ai_session(&self, entry: &quiz::model::AiSessionEntry) {
        if let Some(ref ch) = *self.ai_channel.lock().unwrap() {
            let _ = ch.send(entry.clone());
        }
        if let Some(app) = &self.app {
            let _ = app.emit("uooc-ai-session-progress", entry);
        }
    }
    fn change(&self, f: impl FnOnce(&mut Snapshot)) {
        let mut runtime = self.runtime.lock().unwrap();
        f(&mut runtime.snapshot);
        self.publish(&mut runtime);
    }
    fn client(&self) -> Arc<Client> {
        self.client.read().unwrap().clone()
    }
    fn save_session(&self, client: &Client) -> Result<(), String> {
        let raw = session::serialize(&client.jar)?;
        self.credentials
            .save_uooc_session(&raw)
            .map_err(|_| "UOOC Cookie 无法写入系统密钥存储".into())
    }
    fn freeze(runtime: &mut Runtime, status: TaskStatus, message: &str) {
        for (_, cancel) in runtime.workers.values() {
            cancel.cancel();
        }
        runtime.workers.clear();
        for task in runtime
            .snapshot
            .tasks
            .iter_mut()
            .filter(|t| t.desired_running)
        {
            task.generation += 1;
            task.status = status.clone();
            task.message = message.into();
            for video in task.videos.iter_mut().filter(|v| v.status.active()) {
                video.status = status.clone();
            }
        }
    }
    fn expire_session(runtime: &mut Runtime) {
        runtime.epoch += 1;
        runtime.session_cancel.cancel();
        runtime.session_cancel = CancellationToken::new();
        Self::freeze(
            runtime,
            TaskStatus::AwaitingLogin,
            "UOOC 登录已失效，请重新登录",
        );
        checkin::cancel_locked(runtime, &[], "UOOC 登录已失效");
        runtime.snapshot.session = SessionStatus::LoginRequired;
        for entry in runtime.snapshot.progress.values_mut() {
            entry.refreshing = false;
            entry.error = Some("UOOC 登录已失效，请重新登录".into());
        }
    }
    async fn refresh(self: &Arc<Self>) -> Result<(), String> {
        self.refresh_session(None).await
    }
    // Daily scans share the normal session/list refresh lock, including startup and login.
    async fn refresh_session(
        self: &Arc<Self>,
        automatic_day: Option<chrono::NaiveDate>,
    ) -> Result<(), String> {
        let Ok(_refresh) = self.refresh_lock.try_lock() else {
            return Ok(());
        };
        let (epoch, cancel) = {
            let mut runtime = self.runtime.lock().unwrap();
            if runtime.login.is_some() {
                return Ok(());
            }
            if let Some(day) = automatic_day {
                if !matches!(
                    runtime.snapshot.session,
                    SessionStatus::Ready | SessionStatus::NetworkError
                ) {
                    return Ok(());
                }
                let Some(account) = runtime.snapshot.user.as_ref().map(|user| user.id.clone())
                else {
                    return Ok(());
                };
                runtime
                    .checkins
                    .daily_scans
                    .retain(|(_, date)| *date == day);
                if !runtime.checkins.daily_scans.insert((account, day)) {
                    return Ok(());
                }
            }
            if runtime.snapshot.session != SessionStatus::Ready {
                runtime.snapshot.session = SessionStatus::Checking;
            }
            runtime.snapshot.message = "正在刷新 UOOC 会话和课程…".into();
            self.publish(&mut runtime);
            (runtime.epoch, runtime.session_cancel.clone())
        };
        let client = self.client();
        // The list request always happens, even without cookies or an open /uooc page.
        let result = async {
            let courses = client.courses(&cancel).await?;
            let user = client.user(&cancel).await?;
            Ok::<_, Error>((user, courses))
        }
        .await;
        {
            let mut runtime = self.runtime.lock().unwrap();
            if runtime.epoch != epoch || cancel.is_cancelled() {
                return Ok(());
            }
            match result {
                Ok((user, courses)) => {
                    if runtime.discussion.account_id != user.id {
                        runtime.discussion = DiscussionStoreState {
                            account_id: user.id.clone(),
                            ..DiscussionStoreState::default()
                        };
                    }
                    if runtime
                        .snapshot
                        .user
                        .as_ref()
                        .is_some_and(|old| old.id != user.id)
                    {
                        Self::freeze(&mut runtime, TaskStatus::Paused, "UOOC 账户已变化");
                        checkin::cancel_locked(&mut runtime, &[], "UOOC 账户已变化");
                        runtime.epoch += 1;
                        runtime.session_cancel.cancel();
                        runtime.session_cancel = CancellationToken::new();
                        runtime.snapshot.progress.clear();
                        runtime.snapshot.checkins.clear();
                        runtime.discussion = DiscussionStoreState::default();
                        self.publish_assessments(Assessments::default());
                    }
                    runtime.snapshot.update_courses(user, courses);
                    runtime.snapshot.session = SessionStatus::Ready;
                    runtime.snapshot.message = match self.save_session(&client) {
                        Ok(()) => String::new(),
                        Err(error) => error,
                    };
                }
                Err(error) => {
                    runtime.snapshot.session = if error == Error::Unauthorized {
                        SessionStatus::LoginRequired
                    } else {
                        SessionStatus::NetworkError
                    };
                    runtime.snapshot.message = error.message();
                    Self::freeze(&mut runtime, TaskStatus::AwaitingLogin, &error.message());
                    checkin::cancel_locked(&mut runtime, &[], &error.message());
                    if error == Error::Unauthorized {
                        Self::expire_session(&mut runtime);
                    }
                }
            }
            self.publish(&mut runtime);
        }
        self.reconcile();
        if self.snapshot().session == SessionStatus::Ready {
            self.session_ready().await;
        }
        Ok(())
    }
    fn set_settings(&self, mut settings: Settings) -> Result<(), String> {
        settings.validate()?;
        settings.qa_server_url = normalize_qa_url(&settings.qa_server_url)?;
        let mut runtime = self.runtime.lock().unwrap();
        // 运行中的 worker 启动时已拷贝一份运行设置（runner::run 的 settings 参数），
        // 只有这四个字段会被正在跑的任务读取；讨论与题库地址每次都读最新快照，
        // 可以随时改。permits 只在并发数真的变化时才替换，否则正在等待许可的
        // worker 会拿到一份与 snapshot 脱节的旧信号量、突破新的并发上限。
        if runtime.snapshot.settings.concurrency != settings.concurrency {
            if !runtime.workers.is_empty() {
                return Err("并发数、上报间隔、目标倍率与仅预览需要先暂停全部任务再修改".into());
            }
            *self.permits.write().unwrap() = Arc::new(Semaphore::new(settings.concurrency));
        } else if !runtime.workers.is_empty() {
            let current = &runtime.snapshot.settings;
            if current.report_interval_sec != settings.report_interval_sec
                || current.speed_multiplier != settings.speed_multiplier
                || current.dry_run != settings.dry_run
            {
                return Err("并发数、上报间隔、目标倍率与仅预览需要先暂停全部任务再修改".into());
            }
        }
        runtime.snapshot.settings = settings;
        self.publish(&mut runtime);
        szu_core::settings_sync_signal::mark_dirty(szu_core::settings_sync_items::UOOC_SETTINGS);
        Ok(())
    }
    pub async fn qa_api_key(&self) -> Option<String> {
        self.qa_api_key_for_server(None).await
    }
    pub async fn qa_api_key_for_server(&self, server: Option<&str>) -> Option<String> {
        let (server_url, key) = {
            let r = self.runtime.lock().unwrap();
            let target = server
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| r.snapshot.settings.qa_server_url.clone());
            (target, r.qa_api_key.clone())
        };
        if let Some(key) = &key {
            if !key.trim().is_empty() {
                return Some(key.clone());
            }
        }
        let new_key = quiz::qa::ensure_api_key(&server_url, None).await?;
        let mut r = self.runtime.lock().unwrap();
        r.qa_api_key = Some(new_key.clone());
        self.publish(&mut r);
        Some(new_key)
    }
    pub fn save_qa_api_key(&self, key: String) -> Result<(), String> {
        let trimmed = key.trim().to_string();
        let mut r = self.runtime.lock().unwrap();
        r.qa_api_key = if trimmed.is_empty() { None } else { Some(trimmed) };
        self.publish(&mut r);
        Ok(())
    }
    pub fn reset_qa_api_key(&self) -> Result<(), String> {
        let mut r = self.runtime.lock().unwrap();
        r.qa_api_key = None;
        self.publish(&mut r);
        Ok(())
    }
    pub fn log_debug(&self, stage: &str, message: impl Into<String>) {
        let msg = message.into();
        let Some(app) = &self.app else { return };
        let Some(store) = app.try_state::<szu_core::campus_network::CampusNetworkStore>() else {
            return;
        };
        szu_core::campus_network::diagnostics::record(
            app,
            &store,
            szu_core::campus_network::model::DebugLogEntry {
                timestamp_ms: chrono::Utc::now().timestamp_millis() as u64,
                level: "info".into(),
                source: "uooc".into(),
                stage: stage.into(),
                message: Some(msg),
                ..Default::default()
            },
        );
    }
    pub async fn get_qa_db(&self) -> Result<&quiz::db::QaDatabase, String> {
        self.qa_db
            .get_or_try_init(|| async {
                let db_path = self.path.join("quiz_qa_bank.db");
                quiz::db::QaDatabase::open(&db_path).await
            })
            .await
    }
    /// 解析 UOOC/题库图片引用（data URI、UOOC 域名 URL、`#<pic_id>`）为 `data:<mime>;base64,...`。
    /// 复用 AI 答题侧的域名白名单与题库 pic_id 校验，失败返回空串。
    pub async fn resolve_image_reference(&self, src: &str) -> String {
        ai::ImageResolutionContext::new(self)
            .await
            .resolve(src)
            .await
    }
    /// 以 UOOC 会话拉取图片并转成 `data:<mime>;base64,...`（域名、格式与大小均在 client 内校验）。
    pub async fn fetch_image_as_data_uri(&self, url: &str) -> Result<String, String> {
        let client = self.client.read().unwrap().clone();
        client
            .quiz_image(url, &CancellationToken::new())
            .await
            .map_err(|e| e.message())
    }
    pub async fn build_local_bank(self: &Arc<Self>) -> Result<usize, String> {
        quiz::build_local_bank(self).await
    }
    pub async fn build_local_bank_with_channel(
        self: &Arc<Self>,
        channel: Option<tauri::ipc::Channel<model::BankRebuildProgress>>,
    ) -> Result<usize, String> {
        *self.bank_channel.lock().unwrap() = channel;
        let res = quiz::build_local_bank(self).await;
        let _ = self.bank_channel.lock().unwrap().take();
        res
    }

    /// 已批改/已完成、但本地题库尚无对应题组的任务列表。
    /// 只看开课中/复习模式课程（含结课一个月内的 34），避免为历史课程制造无意义请求。
    fn finished_but_unbanked(
        &self,
        pool: &Assessments,
        banked: &std::collections::HashMap<String, std::collections::HashSet<String>>,
    ) -> Vec<(String, String)> {
        let active: std::collections::HashSet<String> = {
            let r = self.runtime.lock().unwrap();
            r.snapshot
                .courses
                .iter()
                .filter(|c| is_active_course(c))
                .map(|c| c.id.clone())
                .collect()
        };
        let mut out = Vec::new();
        let mut push = |cid: &str, tid: &str| {
            let clean = quiz::qa::sanitize_task_id(tid).to_string();
            if clean.is_empty() || !active.contains(cid) {
                return;
            }
            let already = banked
                .get(cid)
                .is_some_and(|set| set.contains(&clean));
            if !already {
                out.push((cid.to_string(), clean));
            }
        };
        for exam in &pool.exams {
            if exam.status_code >= 20 {
                push(&exam.cid, &exam.task_id);
            }
        }
        for hw in &pool.homeworks {
            if hw.status_code >= 20 || hw.commit_time.is_some() {
                push(&hw.cid, &hw.task_id);
            }
        }
        // 课程测验：从运行时快照里已判定 Passed 的题组补充（官网提交的测验）。
        {
            let r = self.runtime.lock().unwrap();
            for q in r.snapshot.quizzes.values() {
                if q.stage == quiz::model::Stage::Passed {
                    push(&q.cid, &q.task_id);
                }
            }
        }
        out
    }

    /// 补齐本地题库缺失的已批改题组：后台增量建库并同步 uooc-qa-share。
    /// 返回本次调度构建的题组数量。
    pub async fn ensure_missing_graded_banks(self: &Arc<Self>) -> Result<usize, String> {
        if self.snapshot().session != SessionStatus::Ready {
            return Ok(0);
        }
        // 缓存为空/过期时先刷新一次，确保能发现新批改的任务。
        if !self.assessments().loaded {
            self.refresh_assessments().await?;
        }
        self.spawn_missing_graded_banks().await
    }

    /// 补传本地题库中尚未确认上传（`uploaded == false`）的题目。
    ///
    /// 不重建题组、不拉服务端答案：只把本地已有的题目按题组 upsert 到 uooc-qa-share，
    /// 让「本地有答案但一直挂在待同步」的历史遗留记录能被自动清掉。
    pub(crate) async fn sync_pending_bank_uploads(self: &Arc<Self>) -> Result<usize, String> {
        if self.snapshot().session != SessionStatus::Ready {
            return Ok(0);
        }
        let qa_db = self.get_qa_db().await?;
        if qa_db.count_pending_uploads().await? == 0 {
            return Ok(0);
        }
        let (url, saved_key) = {
            let r = self.runtime.lock().unwrap();
            (
                r.snapshot.settings.qa_server_url.clone(),
                r.qa_api_key.clone(),
            )
        };
        let key = match saved_key {
            Some(key) if !key.trim().is_empty() => Some(key),
            _ => self.qa_api_key_for_server(Some(&url)).await,
        };
        let count =
            quiz::qa::upload_pending_questions(qa_db, &url, key.as_deref(), Some(self)).await?;
        if count > 0 {
            szu_core::settings_sync_signal::mark_dirty(
                szu_core::settings_sync_items::UOOC_QA_BANK,
            );
        }
        Ok(count)
    }

    /// 使用当前已缓存的考试/作业列表补齐缺失题组（不重新拉取列表）。
    /// 串行处理：同一时刻只跑一个补库线程，避免一次补齐几十个题组时并发打爆官网与题库服务。
    async fn spawn_missing_graded_banks(self: &Arc<Self>) -> Result<usize, String> {
        if self.app.is_none() {
            return Ok(0);
        }
        let pool = self.assessments();
        let qa_db = self.get_qa_db().await?;
        let banked = qa_db.bank_tids_by_course().await?;
        let missing = self.finished_but_unbanked(&pool, &banked);
        // 本地已有答案、只是从未确认上传的历史题目：不走重建，直接补传。
        let pending_uploads = qa_db.count_pending_uploads().await.unwrap_or(0);
        if missing.is_empty() && pending_uploads == 0 {
            return Ok(0);
        }
        if self
            .bank_sync_running
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            // 已有补库线程在跑，本次直接跳过（它在处理同一批缓存）。
            return Ok(0);
        }
        let scheduled = missing.len();
        let svc = self.clone();
        tauri::async_runtime::spawn(async move {
            for (cid, tid) in missing {
                if let Err(error) = svc.ensure_task_bank_inner(cid.clone(), tid.clone()).await {
                    log::debug!("UOOC 定时增量建库失败 [{cid}/{tid}]: {error}");
                }
            }
            // 补传 uploaded=false 的题目（含已结课课程）。这一步不重建题组，也不拉服务端题库，
            // 只把本地已经有的题按题组 upsert 一次，用于清掉历史遗留的「待同步」标记。
            if let Err(error) = svc.sync_pending_bank_uploads().await {
                log::warn!("UOOC 题库补传失败: {error}");
            }
            svc.bank_sync_running
                .store(false, std::sync::atomic::Ordering::SeqCst);
        });
        Ok(scheduled)
    }

    /// 提交完成后统一的收尾：保存快照、刷新列表、增量入库、广播并通知前端。
    /// 应用内提交与官网窗口确认提交共用，避免两条路径行为不一致。
    pub(crate) async fn finalize_submitted_paper(
        self: &Arc<Self>,
        cid: &str,
        task_id: &str,
        answers: Option<quiz::model::Answers>,
        questions: Option<Vec<quiz::model::Question>>,
    ) {
        let clean_tid = quiz::qa::sanitize_task_id(task_id);
        if let (Some(answers), Some(questions)) = (answers, questions) {
            if !questions.is_empty() {
                if let Ok(qa_db) = self.get_qa_db().await {
                    let now_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis() as i64)
                        .unwrap_or(0);
                    let record = quiz::qa::SubmittedPaperRecord {
                        cid: cid.to_string(),
                        tid: clean_tid.to_string(),
                        task_title: None,
                        questions,
                        answers,
                        submitted_at_ms: now_ms,
                    };
                    if let Err(error) = qa_db.save_submitted_paper(&record).await {
                        log::warn!("保存提交试卷快照失败: {error}");
                    }
                }
            }
        }
        let _ = self.refresh_assessments().await;
        self.ensure_task_bank(cid.to_string(), clean_tid.to_string());
        {
            let mut runtime = self.runtime.lock().unwrap();
            self.publish(&mut runtime);
        }
        if let Some(app) = &self.app {
            let _ = app.emit(
                "uooc-paper-submitted",
                serde_json::json!({"cid": cid, "taskId": clean_tid}),
            );
        }
    }

    /// 题库自动同步/构建计划（供题库页展示「下次自动同步时间」）。
    pub fn bank_sync_schedule(&self) -> model::BankSyncSchedule {
        let last = self
            .bank_sync_last_ms
            .load(std::sync::atomic::Ordering::SeqCst);
        let interval = self
            .bank_sync_interval_sec
            .load(std::sync::atomic::Ordering::SeqCst);
        let next = if interval > 0 {
            last.saturating_add((interval as i64) * 1000)
        } else {
            0
        };
        model::BankSyncSchedule {
            last_at_ms: last,
            interval_sec: interval,
            next_at_ms: next,
        }
    }

    /// 后台确保某题组已进入本地题库；已存在或在途时直接跳过。
    pub fn ensure_task_bank(self: &Arc<Self>, cid: String, tid: String) {
        // 无 app handle（单元测试/离线工具）时不启动后台任务，避免脱离运行时。
        if self.app.is_none() {
            return;
        }
        let svc = self.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(error) = svc.ensure_task_bank_inner(cid, tid).await {
                log::debug!("UOOC 增量建库失败: {error}");
            }
        });
    }

    /// 增量建库的实现：本地题库缺失该题组时才构建并上传，返回是否真正执行了构建。
    async fn ensure_task_bank_inner(
        self: &Arc<Self>,
        cid: String,
        tid: String,
    ) -> Result<bool, String> {
        if self.snapshot().session != SessionStatus::Ready {
            return Ok(false);
        }
        let clean = quiz::qa::sanitize_task_id(&tid).to_string();
        if clean.is_empty() {
            return Ok(false);
        }
        let qa_db = self.get_qa_db().await?;
        // 只查该 tid，避免增量路径整库加载。
        if qa_db.bank_tid_has_answers(&cid, &clean).await? {
            return Ok(false);
        }
        let key = format!("{cid}:{clean}");
        // 同一会话内已尝试过但仍解析不出答案的题组（例如官方隐藏答案且非满分），
        // 不再每个刷新周期重复拉取/上传；账号或会话变化时清空重试。
        let epoch = self.runtime.lock().map_err(|_| "UOOC 状态锁失败")?.epoch;
        {
            let mut guard = self
                .bank_no_answer
                .lock()
                .map_err(|_| "题库任务锁失败")?;
            if guard.0 != epoch {
                guard.0 = epoch;
                guard.1.clear();
            }
            if guard.1.contains(&key) {
                return Ok(false);
            }
        }
        {
            let mut inflight = self.bank_task_inflight.lock().map_err(|_| "题库任务锁失败")?;
            if !inflight.insert(key.clone()) {
                return Ok(false);
            }
        }
        let account = self.snapshot().user.as_ref().map(|u| u.id.clone());
        if self.snapshot().user.as_ref().map(|u| u.id.clone()) != account {
            if let Ok(mut inflight) = self.bank_task_inflight.lock() {
                inflight.remove(&key);
            }
            return Ok(false);
        }
        let result = quiz::build_single_task_group(
            self,
            &cid,
            &clean,
            Some(true),
            quiz::BankSyncMode::Incremental,
        )
        .await;
        if let Ok(mut inflight) = self.bank_task_inflight.lock() {
            inflight.remove(&key);
        }
        match &result {
            Ok(_) => {
                // 构建后仍无答案（未批改/答案隐藏）就记下来，避免周期性反复重试。
                let still_missing = qa_db
                    .bank_tid_has_answers(&cid, &clean)
                    .await
                    .map(|has| !has)
                    .unwrap_or(true);
                if still_missing {
                    if let Ok(mut guard) = self.bank_no_answer.lock() {
                        if guard.0 == epoch {
                            guard.1.insert(key);
                        }
                    }
                }
            }
            Err(_) => {}
        }
        result.map(|_| true).map_err(|e| e)
    }

    /// 拉取指定课程的题组落库，并对给定题目做本地预匹配（带进度推送）。
    pub async fn prepare_qa(
        &self,
        cid: String,
        questions: Vec<quiz::model::Question>,
        on_progress: tauri::ipc::Channel<model::QaPrepareProgress>,
    ) -> Result<model::QaPrepareResult, String> {
        let url = self.snapshot().settings.qa_server_url.clone();
        let key = self.qa_api_key_for_server(Some(&url)).await;
        let qa_db = self.get_qa_db().await?;
        let result = quiz::prematch::prepare_course_bank(
            qa_db,
            &url,
            key.as_deref(),
            &cid,
            &questions,
            Some(&|prog| {
                let _ = on_progress.send(prog);
            }),
        )
        .await?;
        szu_core::settings_sync_signal::mark_dirty(szu_core::settings_sync_items::UOOC_QA_BANK);
        Ok(result)
    }

    /// MCP/headless 用：无进度通道的预匹配。
    pub async fn prepare_qa_silent(
        &self,
        cid: String,
        questions: Vec<quiz::model::Question>,
    ) -> Result<model::QaPrepareResult, String> {
        let url = self.snapshot().settings.qa_server_url.clone();
        let key = self.qa_api_key_for_server(Some(&url)).await;
        let qa_db = self.get_qa_db().await?;
        let result = quiz::prematch::prepare_course_bank(
            qa_db,
            &url,
            key.as_deref(),
            &cid,
            &questions,
            None,
        )
        .await?;
        szu_core::settings_sync_signal::mark_dirty(szu_core::settings_sync_items::UOOC_QA_BANK);
        Ok(result)
    }

    pub async fn full_qa_sync(self: &Arc<Self>) {
        let (_account_id, cids, qa_server_url) = {
            let r = self.runtime.lock().unwrap();
            let Some(user_id) = r.snapshot.user.as_ref().map(|u| u.id.clone()) else {
                return;
            };
            let cids: Vec<String> = r
                .snapshot
                .courses
                .iter()
                .filter(|c| is_active_course(c))
                .map(|c| c.id.clone())
                .collect();
            let server_url = r.snapshot.settings.qa_server_url.clone();
            (user_id, cids, server_url)
        };

        self.log_debug(
            "qa",
            format!(
                "完成登录，开始同步题库：{} 门开课中/复习模式课程拉取服务端题库，历史课程按需补齐…",
                cids.len()
            ),
        );

        let api_key = self.qa_api_key_for_server(Some(&qa_server_url)).await;

        // 只有开课中/复习模式课程允许从服务端拉取题库向量。
        if !cids.is_empty() {
            if let Ok(qa_db) = self.get_qa_db().await {
                match quiz::qa::download_qa_vectors(qa_db, &qa_server_url, api_key.as_deref(), &cids).await {
                    Ok(status) => {
                        self.log_debug(
                            "qa",
                            format!("服务端题库向量缓存拉取成功，已缓存 {} 条题目向量", status.cached_count),
                        );
                    }
                    Err(err) => {
                        self.log_debug("qa", format!("拉取服务端题库向量缓存失败: {err}"));
                    }
                }
            }
        }

        self.log_debug("qa", "开始全量题库构建…");
        match self.build_local_bank().await {
            Ok(count) => {
                self.log_debug("qa", format!("全量题库构建完成，共收录 {count} 道题目"));
            }
            Err(err) => {
                self.log_debug("qa", format!("全量题库构建失败: {err}"));
            }
        }
        szu_core::settings_sync_signal::mark_dirty(
            szu_core::settings_sync_items::UOOC_QA_BANK,
        );
    }
    fn start(self: &Arc<Self>, ids: Vec<String>) -> Result<(), String> {
        if ids.is_empty() {
            return Err("请先选择课程".into());
        }
        let mut added = HashSet::new();
        {
            let mut runtime = self.runtime.lock().unwrap();
            if runtime.snapshot.session != SessionStatus::Ready {
                return Err("请先登录并刷新课程列表".into());
            }
            let account_id = runtime.snapshot.user.as_ref().ok_or("请先登录")?.id.clone();
            let courses = ids
                .iter()
                .map(|id| {
                    runtime
                        .snapshot
                        .courses
                        .iter()
                        .find(|c| &c.id == id)
                        .cloned()
                        .ok_or("只能启动当前开课中的课程".to_owned())
                })
                .collect::<Result<Vec<_>, _>>()?;
            for course in courses {
                if is_review_status(&course.status) {
                    return Err(format!("课程「{}」处于复习模式，无法启动视频任务", course.title));
                }
                if let Some(task) = runtime
                    .snapshot
                    .tasks
                    .iter_mut()
                    .find(|t| t.course.id == course.id)
                {
                    if task.account_id == account_id {
                        continue;
                    }
                    task.account_id = account_id.clone();
                    added.insert(course.id.clone());
                    task.course = course;
                    task.desired_running = true;
                    task.status = TaskStatus::Queued;
                    task.message.clear();
                    task.videos.clear();
                } else {
                    added.insert(course.id.clone());
                    runtime.snapshot.tasks.push(CourseTask {
                        course,
                        account_id: account_id.clone(),
                        desired_running: true,
                        status: TaskStatus::Queued,
                        message: String::new(),
                        videos: vec![],
                        generation: 0,
                    });
                }
            }
            self.publish(&mut runtime);
        }
        if !added.is_empty() {
            self.reconcile_selected(Some(&added));
        }
        Ok(())
    }
    fn control(self: &Arc<Self>, ids: Vec<String>, action: TaskAction) -> Result<(), String> {
        self.control_generation(ids, action, None)
    }
    fn control_generation(
        self: &Arc<Self>,
        ids: Vec<String>,
        action: TaskAction,
        background_generation: Option<u64>,
    ) -> Result<(), String> {
        let mut resuming = HashSet::new();
        {
            let mut runtime = self.runtime.lock().unwrap();
            if background_generation
                .is_some_and(|generation| generation != runtime.background_generation)
            {
                return Ok(());
            }
            if matches!(action, TaskAction::Resume)
                && runtime.snapshot.session != SessionStatus::Ready
            {
                return Err("请先登录并刷新课程列表".into());
            }
            let targets: Vec<_> = runtime
                .snapshot
                .tasks
                .iter()
                .filter(|t| {
                    runtime
                        .snapshot
                        .user
                        .as_ref()
                        .is_none_or(|user| user.id == t.account_id)
                })
                .filter(|t| ids.is_empty() || ids.contains(&t.course.id))
                .filter(|t| match action {
                    TaskAction::Pause => t.desired_running || t.status.active(),
                    TaskAction::Resume => {
                        !t.status.active()
                            && (!ids.is_empty()
                                || !matches!(t.status, TaskStatus::Completed | TaskStatus::DryRun))
                    }
                    TaskAction::Stop => !matches!(
                        t.status,
                        TaskStatus::Completed | TaskStatus::DryRun | TaskStatus::Stopped
                    ),
                    TaskAction::Delete => true,
                })
                .map(|t| t.course.id.clone())
                .collect();
            if matches!(action, TaskAction::Delete) {
                for id in &targets {
                    if let Some((_, token)) = runtime.workers.remove(id) {
                        token.cancel();
                    }
                    runtime.snapshot.quizzes.remove(id);
                    runtime.snapshot.discussions.remove(id);
                    runtime.discussion.courses.remove(id);
                    runtime.snapshot.checkins.remove(id);
                }
                runtime.snapshot.tasks.retain(|t| !targets.contains(&t.course.id));
                self.publish(&mut runtime);
            } else {
                if background_generation.is_some() && matches!(action, TaskAction::Stop) {
                    checkin::cancel_locked(&mut runtime, &[], "已停止后台任务");
                }
                for id in targets {
                    if matches!(action, TaskAction::Resume) {
                        resuming.insert(id.clone());
                    }
                    if let Some((_, token)) = runtime.workers.remove(&id) {
                        token.cancel();
                    }
                    let task = runtime
                        .snapshot
                        .tasks
                        .iter_mut()
                        .find(|t| t.course.id == id)
                        .unwrap();
                    task.generation += 1;
                    task.desired_running = matches!(action, TaskAction::Resume);
                    task.status = match action {
                        TaskAction::Pause => TaskStatus::Paused,
                        TaskAction::Resume => TaskStatus::Queued,
                        TaskAction::Stop => TaskStatus::Stopped,
                        TaskAction::Delete => unreachable!(),
                    };
                    task.message.clear();
                    for video in task.videos.iter_mut().filter(|v| v.status.active()) {
                        video.status = task.status.clone();
                    }
                }
                self.publish(&mut runtime);
            }
        }
        if !resuming.is_empty() {
            self.reconcile_selected(Some(&resuming));
        } else {
            let _ = self.sync_platform();
        }
        Ok(())
    }
    fn reconcile(self: &Arc<Self>) {
        self.reconcile_selected(None);
    }
    fn reconcile_selected(self: &Arc<Self>, selected: Option<&HashSet<String>>) {
        let mut starts = vec![];
        {
            let mut runtime = self.runtime.lock().unwrap();
            if runtime.snapshot.session == SessionStatus::Ready {
                let user = runtime
                    .snapshot
                    .user
                    .as_ref()
                    .map(|u| u.id.clone())
                    .unwrap_or_default();
                let courses = runtime.snapshot.courses.clone();
                let existing: Vec<_> = runtime.workers.keys().cloned().collect();
                let mut cancel_ids = vec![];
                for task in &mut runtime.snapshot.tasks {
                    if !task.desired_running {
                        continue;
                    }
                    if task.status == TaskStatus::AwaitingDecision {
                        continue;
                    }
                    if selected.is_some_and(|ids| !ids.contains(&task.course.id)) {
                        continue;
                    }
                    if task.account_id != user || !courses.iter().any(|c| c.id == task.course.id) {
                        task.generation += 1;
                        task.desired_running = false;
                        task.status = TaskStatus::Stopped;
                        task.message = "账户已变化或课程不再处于开课中".into();
                        cancel_ids.push(task.course.id.clone());
                        continue;
                    }
                    if is_review_status(&task.course.status) {
                        task.generation += 1;
                        task.desired_running = false;
                        task.status = TaskStatus::Stopped;
                        task.message = "课程已进入复习模式，无法看视频与做测验/作业".into();
                        cancel_ids.push(task.course.id.clone());
                        continue;
                    }
                    if existing.contains(&task.course.id) {
                        continue;
                    }
                    task.generation += 1;
                    task.status = TaskStatus::Queued;
                    task.message.clear();
                    // Preserve completed rows across resume; discovery reconciles fresh server state.
                    task.videos
                        .retain(|video| video.status == TaskStatus::Completed);
                    starts.push((
                        task.course.id.clone(),
                        task.generation,
                        CancellationToken::new(),
                    ));
                }
                for id in cancel_ids {
                    if let Some((_, token)) = runtime.workers.remove(&id) {
                        token.cancel();
                    }
                }
                for (id, generation, token) in &starts {
                    runtime
                        .workers
                        .insert(id.clone(), (*generation, token.clone()));
                }
            }
            self.publish(&mut runtime);
        }
        if let Err(error) = self.sync_platform() {
            self.system_pause(&error);
            return;
        }
        for (cid, generation, cancel) in starts {
            let service = self.clone();
            let client = self.client();
            let settings = self.snapshot().settings;
            let permits = self.permits.read().unwrap().clone();
            tauri::async_runtime::spawn(async move {
                let result = runner::run(
                    service.clone(),
                    client.clone(),
                    cid.clone(),
                    generation,
                    settings,
                    permits,
                    cancel.clone(),
                )
                .await;
                if !cancel.is_cancelled() {
                    let _ = service.fetch_progress(&cid, &cancel).await;
                }
                let resume = result == Ok(TaskStatus::Queued);
                service.finish(&cid, generation, result, &client);
                if resume {
                    service.reconcile();
                }
            });
        }
    }
    fn finish(
        self: &Arc<Self>,
        cid: &str,
        generation: u64,
        result: Result<TaskStatus, Error>,
        client: &Client,
    ) {
        {
            let mut runtime = self.runtime.lock().unwrap();
            if runtime.workers.get(cid).map(|(g, _)| *g) != Some(generation) {
                return;
            }
            runtime.workers.remove(cid);
            if result == Err(Error::Unauthorized) {
                Self::expire_session(&mut runtime);
            } else if let Some(task) = runtime
                .snapshot
                .tasks
                .iter_mut()
                .find(|t| t.course.id == cid && t.generation == generation)
            {
                task.desired_running = matches!(
                    result,
                    Ok(TaskStatus::Queued | TaskStatus::AwaitingDecision)
                );
                task.status = result.clone().unwrap_or(TaskStatus::Failed);
                task.message = match &result {
                    Err(error) => error.message(),
                    Ok(TaskStatus::Blocked) => "需要先在官网完成前置任务或测验，再继续".into(),
                    Ok(TaskStatus::Failed) => "部分视频失败或无法解析，请查看视频详情".into(),
                    _ => String::new(),
                };
            }
            let log_msg = format!(
                "课程 {cid}：{}",
                result
                    .as_ref()
                    .map(|s| format!("{s:?}"))
                    .unwrap_or_else(|e| e.message())
            );
            self.log_debug("task", &log_msg);
            runtime.snapshot.logs.push(log_msg);
            if let Err(error) = self.save_session(client) {
                runtime.snapshot.message = error;
            }
            self.publish(&mut runtime);
        }
        let _ = self.sync_platform();
    }
    fn task_change(&self, cid: &str, generation: u64, f: impl FnOnce(&mut CourseTask)) {
        let mut runtime = self.runtime.lock().unwrap();
        if runtime.workers.get(cid).map(|(g, _)| *g) != Some(generation) {
            return;
        }
        if let Some(task) = runtime
            .snapshot
            .tasks
            .iter_mut()
            .find(|t| t.course.id == cid && t.generation == generation)
        {
            f(task);
        }
        self.publish(&mut runtime);
    }
    fn system_pause(&self, message: &str) {
        self.system_pause_generation(message, None);
    }
    fn system_pause_generation(&self, message: &str, background_generation: Option<u64>) {
        {
            let mut runtime = self.runtime.lock().unwrap();
            if background_generation
                .is_some_and(|generation| generation != runtime.background_generation)
            {
                return;
            }
            Self::freeze(&mut runtime, TaskStatus::SystemPaused, message);
            checkin::cancel_locked(&mut runtime, &[], message);
            runtime.snapshot.message = message.into();
            self.publish(&mut runtime);
        }
        let _ = self.sync_platform();
    }
    fn sync_platform(&self) -> Result<(), String> {
        // Serialize native updates with state changes; an old completion cannot stop a new run.
        let mut runtime = self.runtime.lock().unwrap();
        let count = runtime.workers.len()
            + runtime.checkins.queue.len()
            + usize::from(
                runtime
                    .checkins
                    .active
                    .as_ref()
                    .is_some_and(|job| !job.cancel.is_cancelled()),
            );
        if count > 0 && !runtime.background_active {
            runtime.background_generation += 1;
        }
        runtime.background_active = count > 0;
        platform::running(count, runtime.background_generation)
    }

    pub async fn list_exams(&self, cid: Option<&str>) -> Result<Vec<ExamTask>, String> {
        let cancel = CancellationToken::new();
        let client = self.client.read().unwrap().clone();
        let (courses, is_ready) = {
            let r = self.runtime.lock().unwrap();
            (r.snapshot.courses.clone(), r.snapshot.session == SessionStatus::Ready)
        };
        if !is_ready {
            return Err("请先登录 UOOC".into());
        }

        let target_courses: Vec<(String, String)> = if let Some(target_cid) = cid {
            let matched: Vec<(String, String)> = courses
                .into_iter()
                .filter(|c| c.id == target_cid)
                .map(|c| (c.id, c.title))
                .collect();
            if matched.is_empty() {
                vec![(target_cid.to_string(), String::new())]
            } else {
                matched
            }
        } else {
            courses
                .into_iter()
                .map(|c| (c.id, c.title))
                .collect()
        };

        let mut all_tasks = Vec::new();
        for (course_id, course_title) in target_courses {
            if let Ok(rows) = client.exam_list(&course_id, &cancel).await {
                for row in rows {
                    let task_id = id(&row["task_id"])
                        .or_else(|| id(&row["id"]))
                        .unwrap_or_default();
                    let exam_id = id(&row["id"]).unwrap_or_else(|| task_id.clone());
                    let title = text(&row["title"]);
                    let title = if title.is_empty() {
                        text(&row["name"])
                    } else {
                        title
                    };
                    let start_time = text(&row["start_time"]);
                    let end_time = text(&row["end_time"]);
                    let mut limit_time = number(&row["limit_time"]) as u64;
                    if limit_time == 0 {
                        limit_time = number(&row["time_limit"]) as u64;
                    }
                    if limit_time == 0 {
                        limit_time = number(&row["exam_time"]) as u64;
                    }
                    let status_text = text(&row["status"]);
                    let mut status_code = if row.get("status_code").is_some() {
                        number(&row["status_code"]) as i32
                    } else {
                        number(&row["status"]) as i32
                    };
                    if status_code == 0 && (status_text == "已批改" || status_text == "已完成") {
                        status_code = 20;
                    }
                    let can_do = row["state"]["do"].as_bool().unwrap_or_else(|| {
                        status_code == 0 || status_code == 1
                    });
                    let can_view = row["state"]["view"].as_bool().unwrap_or_else(|| {
                        text(&row["allow_view_paper"]) == "1"
                    });
                    let can_eval = row["state"]["eval"].as_bool().unwrap_or(false);
                    let chance = number(&row["chance"]) as u32;
                    let submit_count = number(&row["submit_count"]) as u32;
                    let score = row.get("score").and_then(|v| {
                        v.as_f64().or_else(|| {
                            v.as_str().and_then(|s| s.trim().parse::<f64>().ok())
                        })
                    });
                    let paper_id = id(&row["paper_id"]).or_else(|| id(&row["upid"]));
                    let chapter_text = text(&row["chapter_text"]);
                    let chapter_text = if chapter_text.is_empty() {
                        text(&row["chapter_name"])
                    } else {
                        chapter_text
                    };
                    let chapter_text = if chapter_text.is_empty() { None } else { Some(chapter_text) };
                    let section_text = text(&row["section_text"]);
                    let section_text = if section_text.is_empty() {
                        text(&row["section_name"])
                    } else {
                        section_text
                    };
                    let section_text = if section_text.is_empty() { None } else { Some(section_text) };

                    all_tasks.push(ExamTask {
                        id: exam_id,
                        title,
                        cid: course_id.clone(),
                        course_name: course_title.clone(),
                        start_time,
                        end_time,
                        limit_time,
                        status: status_code,
                        status_text,
                        status_code,
                        can_do,
                        can_view,
                        can_eval,
                        chance,
                        submit_count,
                        score,
                        paper_id,
                        task_id,
                        chapter_text,
                        section_text,
                    });
                }
            }
        }
        Ok(all_tasks)
    }

    /// 从已缓存的考试/作业列表里定位任务所属课程。
    async fn cid_for_task(&self, task_id: &str) -> Result<String, String> {
        let assessments = self.assessments();
        let cid = assessments
            .exams
            .iter()
            .find(|task| task.task_id == task_id)
            .map(|task| task.cid.clone())
            .or_else(|| {
                assessments
                    .homeworks
                    .iter()
                    .find(|task| task.task_id == task_id)
                    .map(|task| task.cid.clone())
            });
        if let Some(cid) = cid {
            return Ok(cid);
        }
        // 列表可能尚未加载完成，兜底走一次远端查询（不使用空列表误判为不存在）。
        let exams = self.list_exams(None).await?;
        if let Some(exam) = exams.into_iter().find(|exam| exam.task_id == task_id) {
            return Ok(exam.cid);
        }
        let homeworks = self.list_homeworks(None).await?;
        homeworks
            .into_iter()
            .find(|hw| hw.task_id == task_id)
            .map(|hw| hw.cid)
            .ok_or_else(|| "未找到该任务所属课程".into())
    }

    /// 查询官网任务状态，判断试卷/任务是否已提交。
    ///
    /// `/exam/taskInfo` 的 `status` 是任务发布状态：真实抓取中，已提交且已批改的
    /// 作业仍返回 `status: "1"`。提交状态以任务列表为准（`status_code >= 20`
    /// 或存在 `commit_time`）；列表不可用时再退回 taskInfo，作为兼容性兜底。
    pub async fn paper_submitted(&self, cid: &str, task_id: &str) -> Result<bool, String> {
        // 1. 已缓存的考试/作业列表（refresh_assessments 定期刷新）优先。
        if let Some(submitted) = assessment_submitted(&self.assessments(), task_id) {
            return Ok(submitted);
        }

        // 2. 缓存未命中（例如刚打开、列表尚未刷新）时直接查远端任务列表。
        let cancel = CancellationToken::new();
        let client = self.client();
        for rows in [
            client.exam_list(cid, &cancel).await.ok(),
            client.homework_list(cid, &cancel).await.ok(),
            client.quiz_list(cid, &cancel).await.ok(),
        ] {
            if let Some(rows) = rows {
                if let Some(row) = rows.iter().find(|row| {
                    id(&row["task_id"]).as_deref() == Some(task_id)
                        || id(&row["id"]).as_deref() == Some(task_id)
                }) {
                    let submitted = assessment_row_submitted(row);
                    if submitted {
                        // 只更新内存中的已提交状态，避免后续轮询反复读到旧缓存；
                        // 不额外拉取全部考试/作业列表，完整刷新交给 finalize_submitted_paper。
                        self.mark_assessment_submitted(task_id);
                    }
                    return Ok(submitted);
                }
            }
        }

        // 3. 列表均不可用时的兜底：taskInfo.status >= 2。
        let value = client
            .exam_task_info(task_id, cid, &cancel)
            .await
            .map_err(|error| error.message())?;
        let submitted = task_info_submitted(&value);
        if submitted {
            self.mark_assessment_submitted(task_id);
        }
        Ok(submitted)
    }

    fn mark_assessment_submitted(&self, task_id: &str) {
        let mut current = self.assessments.lock().unwrap();
        let mut changed = false;
        for exam in &mut current.exams {
            if exam.task_id == task_id && exam.status_code < 20 {
                exam.status_code = 20;
                exam.status_text = "已提交".into();
                changed = true;
            }
        }
        for homework in &mut current.homeworks {
            if homework.task_id == task_id
                && homework.status_code < 20
                && homework.commit_time.is_none()
            {
                homework.status_code = 20;
                homework.status_text = "已提交".into();
                homework.commit_time = Some(now_ms().to_string());
                changed = true;
            }
        }
        if changed {
            let next = current.clone();
            drop(current);
            self.assessment_subscribers
                .broadcast(&UoocAssessmentsEvent::Snapshot(Box::new(next)));
        }
    }

    pub async fn get_exam_paper(self: &Arc<Self>, cid: &str, task_id: &str) -> Result<ExamPaper, String> {
        let cancel = CancellationToken::new();
        let client = self.client.read().unwrap().clone();
        {
            let r = self.runtime.lock().unwrap();
            if r.snapshot.session != SessionStatus::Ready {
                return Err("请先登录 UOOC".into());
            }
        }

        // 自动知晓课程公告与评价提醒
        let _ = client.set_know_review(cid, &cancel).await;

        let info = client.exam_task_info(task_id, cid, &cancel).await.ok();
        let title = info.as_ref()
            .and_then(|v| v["title"].as_str().or_else(|| v["name"].as_str()))
            .unwrap_or("课程考核")
            .to_string();
        let limit_time = info.as_ref()
            .map(|v| number(&v["limit_time"]) as u64)
            .filter(|&t| t > 0)
            .or_else(|| info.as_ref().map(|v| number(&v["time_limit"]) as u64))
            .filter(|&t| t > 0)
            .or_else(|| info.as_ref().map(|v| number(&v["exam_time"]) as u64))
            .unwrap_or(0);
        // 与 paper_submitted 共用规则：列表状态才是提交状态，taskInfo.status 是发布状态。
        let is_submitted = self.paper_submitted(cid, task_id).await.unwrap_or_else(|_| {
            info.as_ref().is_some_and(task_info_submitted)
        });

        let mut questions = Vec::new();
        let mut answers = quiz::model::Answers::new();
        // 官网标准答案/排除项/批注与学生作答分离保存，避免相互覆盖。
        let mut correct_answers = quiz::model::Answers::new();
        let mut wrong_answers = quiz::model::Answers::new();
        let mut question_results = std::collections::BTreeMap::new();
        let mut reviews = Vec::new();

        let clean_tid = quiz::qa::sanitize_task_id(task_id);
        let submitted = if let Ok(qa_db) = self.get_qa_db().await {
            qa_db.get_submitted_paper(Some(cid), clean_tid).await.ok().flatten()
        } else {
            None
        };

        // 已提交试卷的学生作答优先级：官网 student_answers > 本地提交快照 > 官网标准答案。
        // 官网偶尔会把 student_answer/answer 都置空，此时不能让本地快照被清空；但也不能
        // 把官网公布的标准答案误当作学生作答写回本地。
        let mut answers_from_view = |d: quiz::qa::ExamViewDetails, questions: &mut Vec<_>, answers: &mut quiz::model::Answers| {
            if d.questions.is_empty() {
                return;
            }
            let picked = if !d.student_answers.is_empty() {
                d.student_answers.clone()
            } else if let Some(snapshot) = submitted.as_ref() {
                // 按题目 id 对齐，避免题序不同导致答案落到错误的题目上。
                snapshot.answers.iter().map(|(qid, answer)| {
                    let mapped = d.questions.iter().find(|q| q.id == *qid)
                        .or_else(|| snapshot.questions.iter().find(|q| q.id == *qid))
                        .map(|q| q.id.clone())
                        .unwrap_or_else(|| qid.clone());
                    (mapped, answer.clone())
                }).collect()
            } else {
                d.answers.clone()
            };
            correct_answers = d.answers;
            wrong_answers = d.wrong_answers;
            question_results = d.question_results;
            reviews = d.reviews;
            *questions = d.questions;
            *answers = picked;
        };

        // 1. 若为已完成测验/已提交任务，优先通过 /exam/view 获取已完成题目、作答及评分
        if is_submitted {
            let view_url = format!("{}/exam/view?cid={cid}&tid={task_id}", client.origin());
            if let Ok(view_bytes) = client.quiz_http(&view_url, None, &cancel).await {
                if let Some(d) = quiz::qa::parse_exam_view_details_with_submitted(&view_bytes, submitted.as_ref()) {
                    answers_from_view(d, &mut questions, &mut answers);
                }
            }
        }

        // 2. 未提交试卷：首次打开时保存一次空草稿固定官网题序，再拉题单。
        // 官方页面打开试卷后会自动存一次草稿，之后 /exam/getTaskPaper 才返回稳定顺序。
        // 只在本地 marker 不存在时执行：重复保存空草稿会覆盖用户在官网已存答案。
        if questions.is_empty() && !is_submitted {
            // 用 tid 哈希作文件名，避免任意 tid（含 ? 或 ..）造成路径穿越。
            let marker = self.path.join(format!(
                "exam_order_stable_{}.marker",
                szu_core::hex::encode(&<sha1::Sha1 as sha1::Digest>::digest(clean_tid.as_bytes()))
            ));
            if !marker.exists() {
                if let Ok(p) = quiz::paper(&client, clean_tid, &cancel).await {
                    if !p.fields.is_empty() {
                        let save_url = format!("{}/exam/{}", client.origin(), clean_tid);
                        if client.quiz_http(&save_url, Some(&p.fields), &cancel).await.is_ok() {
                            // 标记已固定题序；写 marker 失败只是下次会再存一次，不会造成数据丢失。
                            let _ = std::fs::write(&marker, b"1");
                        }
                    }
                }
            }
        }

        // 3. 若未提交或 /exam/view 未能获取到题目，通过 /exam/getTaskPaper 获取题单
        if questions.is_empty() {
            let tp_url = format!("{}/exam/getTaskPaper?tid={task_id}", client.origin());
            if let Ok(bytes) = client.quiz_http(&tp_url, None, &cancel).await {
                if let Some((q_list, a_list)) = quiz::qa::parse_task_paper(&bytes) {
                    questions = q_list;
                    answers = a_list;
                }
            }
        }

        // 4. 若仍为空且尚未尝试过 /exam/view，则兜底尝试 /exam/view
        if questions.is_empty() && !is_submitted {
            let view_url = format!("{}/exam/view?cid={cid}&tid={task_id}", client.origin());
            if let Ok(view_bytes) = client.quiz_http(&view_url, None, &cancel).await {
                if let Some(d) = quiz::qa::parse_exam_view_details_with_submitted(&view_bytes, submitted.as_ref()) {
                    answers_from_view(d, &mut questions, &mut answers);
                }
            }
        }

        // 5. HTML 文档页面解析兜底
        if questions.is_empty() {
            if let Ok(html) = client.quiz_document(task_id, &cancel).await {
                if let Ok(url) = format!("{}/exam/{task_id}", client.origin()).parse() {
                    if let Ok(p) = quiz::protocol::parse(&html, &url, task_id) {
                        questions = p.questions;
                    }
                }
            }
        }

        // 6. 若仍为空但有本地持久化的提交快照，直接使用提交快照
        if questions.is_empty() {
            if let Some(sub) = &submitted {
                questions = sub.questions.clone();
                answers = sub.answers.clone();
            }
        }

        if questions.is_empty() {
            return Err("无法获取试卷题目，可能考试/测验尚未开始或需要官方页面处理".into());
        }

        // `/exam/view`、`getTaskPaper` 的题干可能是富 HTML，先统一成 Markdown 富文本。
        quiz::qa::normalize_question_rich_text(&mut questions, client.origin());

        // 题干/选项中的 Markdown 图片在展示与 AI 作答前水合为 data URI；
        // 单张失败不阻塞整张试卷。
        let _ = quiz::hydrate_question_images(&client, &mut questions, &cancel, false).await;

        // 已提交试卷：若本地题库尚无该题组，后台增量建库并同步 uooc-qa-share。
        // 官网提交（验证码流程）不经过应用内 submit_exam，需要这条触发兜底。
        // 仅在已解析出判分数据（正确答案或排除项）时构建，避免把未批改的空题组先写进题库。
        if is_submitted && (!correct_answers.is_empty() || !wrong_answers.is_empty()) {
            self.ensure_task_bank(cid.to_string(), task_id.to_string());
        }

        // 打开试卷时不执行阻断式匹配题库与向量嵌入搜索，保持毫秒级打开；用户进入试卷后可手动点击“匹配题库”
        Ok(ExamPaper {
            task_id: task_id.to_string(),
            title,
            cid: cid.to_string(),
            limit_time,
            questions,
            answers,
            correct_answers,
            wrong_answers,
            question_results,
            reviews,
            is_submitted,
        })
    }

    pub async fn auto_ensure_course_evaluated(&self, cid: &str) -> Result<bool, String> {
        let cancel = CancellationToken::new();
        let client = self.client.read().unwrap().clone();

        // 1. 先触发强制知晓确认
        let _ = client.set_know_review(cid, &cancel).await;

        // 2. 检查课程评价状态
        let comment_check = client.course_comment(cid, &cancel).await;
        let mut needs_comment = match comment_check {
            Ok(v) => {
                let has = v.get("has_comment")
                    .or_else(|| v.get("status"))
                    .or_else(|| v.get("is_comment"));
                match has {
                    Some(val) => number(val) == 0.0 && val.as_bool() != Some(true),
                    None => true,
                }
            }
            Err(_) => true,
        };

        for _ in 0..2 {
            if !needs_comment {
                break;
            }
            let _ = client
                .add_course_comment(
                    cid,
                    5,
                    "课程内容丰富，逻辑清晰，获益匪浅，值得推荐！",
                    &cancel,
                )
                .await;
            // 重新查询确认评价已生效；官网有时要求先知晓公告后才接受评价。
            let _ = client.set_know_review(cid, &cancel).await;
            needs_comment = match client.course_comment(cid, &cancel).await {
                Ok(v) => v
                    .get("has_comment")
                    .or_else(|| v.get("status"))
                    .or_else(|| v.get("is_comment"))
                    .map(|val| number(val) == 0.0 && val.as_bool() != Some(true))
                    .unwrap_or(true),
                Err(_) => true,
            };
        }
        Ok(!needs_comment)
    }

    /// 把用户本人作答打包并分享到 uooc-qa-share 的隔离区（/api/share/bundles）。
    /// 只读取本地提交快照与官网题单，不触发 get_exam_paper 的题库构建；
    /// 绝不把官网标准答案当作本人作答发布。返回可访问的分享链接。
    pub async fn share_own_answers(self: &Arc<Self>, cid: &str, task_id: &str) -> Result<String, String> {
        let clean_tid = quiz::qa::sanitize_task_id(task_id);
        let qa_db = self.get_qa_db().await?;
        let submitted = qa_db.get_submitted_paper(Some(cid), clean_tid).await.ok().flatten();
        let cancel = CancellationToken::new();
        let client = self.client();
        let mut questions = Vec::new();
        let mut own_answers = std::collections::BTreeMap::new();
        if let Some(snapshot) = &submitted {
            questions = snapshot.questions.clone();
            own_answers = snapshot.answers.clone();
        }
        if questions.is_empty() {
            let tp_url = format!("{}/exam/getTaskPaper?tid={}", client.origin(), clean_tid);
            if let Ok(bytes) = client.quiz_http(&tp_url, None, &cancel).await {
                if let Ok(val) = serde_json::from_slice::<Value>(&bytes) {
                    let list = val["data"]["questions"]
                        .as_array()
                        .or_else(|| val["questions"].as_array())
                        .or_else(|| val["data"].as_array());
                    if let Some(list) = list {
                        // 只取 student_answer；parse_task_paper 的 answer 字段可能是官网标准答案。
                        for item in list {
                            if let Some(qid) = id(&item["id"]).or_else(|| id(&item["question_id"])) {
                                let vals: Vec<String> = item["student_answer"]
                                    .as_array()
                                    .map(|arr| {
                                        arr.iter()
                                            .filter_map(|v| v.as_str().map(str::to_string))
                                            .collect()
                                    })
                                    .unwrap_or_default();
                                if !vals.is_empty() {
                                    own_answers.insert(qid, vals);
                                }
                            }
                        }
                        if let Some((q_list, _)) = quiz::qa::parse_task_paper(&bytes) {
                            questions = q_list;
                        }
                    }
                }
            }
        }
        if questions.is_empty() {
            return Err("无法获取试卷题目，请先打开或提交试卷".into());
        }
        if own_answers.is_empty() {
            // 已提交试卷若官网未返回学生作答，也不能用标准答案兜底。
            return Err("没有找到你本人作答的答案，无法分享".into());
        }
        quiz::qa::normalize_question_rich_text(&mut questions, client.origin());
        let info = client.exam_task_info(clean_tid, cid, &cancel).await.ok();
        let title = info
            .as_ref()
            .and_then(|v| v["title"].as_str().or_else(|| v["name"].as_str()))
            .map(str::to_string)
            .unwrap_or_else(|| submitted.as_ref().and_then(|s| s.task_title.clone()).unwrap_or_default());
        let course_title = self
            .snapshot()
            .courses
            .iter()
            .find(|c| c.id == cid)
            .map(|c| c.title.clone())
            .unwrap_or_default();
        let bundle = share::build_own_answer_bundle(
            cid,
            clean_tid,
            &title,
            &course_title,
            &questions,
            &own_answers,
        )?;
        let server_url = self.snapshot().settings.qa_server_url.clone();
        let api_base = quiz::qa::resolve_api_base(&server_url);
        let api_key = self.qa_api_key_for_server(Some(&server_url)).await;
        let client = quiz::qa::http_client()?;
        let mut req = client
            .post(format!("{api_base}/share/bundles"))
            .json(&serde_json::json!({ "json": bundle }));
        if let Some(key) = api_key.filter(|k| !k.trim().is_empty()) {
            req = req.header("x-api-key", key.trim());
        }
        let response = req
            .send()
            .await
            .map_err(|e| format!("分享请求失败: {e}"))?;
        let status = response.status();
        let body: Value = response
            .json()
            .await
            .unwrap_or_else(|_| json!({ "ok": false, "error": "分享服务返回格式无效" }));
        if !status.is_success() || body.get("ok").and_then(Value::as_bool) != Some(true) {
            let error = body
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("分享失败");
            return Err(format!("分享我的作答失败: {error}"));
        }
        let share_id = body
            .get("bundle")
            .and_then(|b| b.get("share_id"))
            .or_else(|| body.get("share_id"))
            .and_then(Value::as_str)
            .ok_or("分享服务未返回分享编号")?;
        let origin = server_url.trim_end_matches('/');
        Ok(format!("{origin}/share/{share_id}"))
    }

    /// 官方客户端把整份试卷的答案编码为 `data` JSON 数组提交（源码 `getAnswerList()`）：
    /// 每题一条 `{qid, answer, options}`；多选题的 `answer` 按字典序排序；问答题（type 50）
    /// 额外 push 一条 `{qid, answer: "read"}` 标记主题干已读。题目携带官网原始 type 代码时
    /// 严格按 `50` 判定；缺失代码（旧缓存/手工构造）时回退到「主观题 + 无选项 + 无填空」
    /// 启发式并记录 debug 日志。`answer` 与 `options` 覆盖所有题目（未作答的题为空数组），
    /// 服务端据此校验。非数字 ID 的题无法编码为官方 qid，跳过并记录 warn。
    fn exam_data_fields(
        answers: &quiz::model::Answers,
        questions: &[quiz::model::Question],
        reason: Option<&str>,
    ) -> Result<Vec<(String, String)>, String> {
        use quiz::model::Kind;

        let empty = Vec::new();
        let mut data: Vec<serde_json::Value> = Vec::with_capacity(questions.len());
        for q in questions {
            let selected = answers.get(&q.id).unwrap_or(&empty);
            let mut answer: Vec<String> = selected.clone();
            if q.kind == Kind::Multiple {
                answer.sort();
            }
            let options: Vec<serde_json::Value> = q
                .options
                .iter()
                .map(|o| {
                    serde_json::json!({
                        "text": o.text,
                        "key": o.id,
                        "keyText": o.id,
                        "checked": answer.iter().any(|a| quiz::qa::is_option_match(o, a)),
                    })
                })
                .collect();
            let qid = match q.id.parse::<i64>() {
                Ok(id) => id,
                Err(_) => {
                    log::warn!("试卷题目 ID 不是数字，跳过提交: {}", q.id);
                    continue;
                }
            };
            data.push(serde_json::json!({
                "qid": qid,
                "answer": answer,
                "options": options,
            }));
            // type 50 问答题：官方对主题干额外标记已读。优先使用官网原始题型代码；
            // 老数据没有代码时退回「主观题 + 无选项 + 无填空」启发式（可能多标 type 40）。
            let needs_read = match q.question_type_code.as_deref() {
                Some(code) => code == "50",
                None => {
                    log::debug!(
                        "题目 {} 缺少官网题型代码，read 标记使用启发式判定",
                        q.id
                    );
                    q.kind == Kind::Subjective && q.options.is_empty() && q.blanks == 0
                }
            };
            if needs_read {
                data.push(serde_json::json!({"qid": qid, "answer": "read"}));
            }
        }
        let mut fields = vec![(
            "data".to_string(),
            serde_json::to_string(&data).map_err(|e| format!("序列化试卷答案失败: {e}"))?,
        )];
        if let Some(r) = reason {
            fields.push(("reason".to_string(), r.to_string()));
        }
        Ok(fields)
    }

    /// 601 只在响应明确提到课程评价（中文「评价」或英文字段 comment）时才视为
    /// 评价问题。AFS 验证码字段、其它必填项以及空 details 一律不再自动发表评价，
    /// 避免在含义不明的错误上产生错误的副作用。
    fn is_evaluation_601(msg: &str, details: &[String]) -> bool {
        let lower = msg.to_ascii_lowercase();
        lower.contains("评价")
            || lower.contains("comment")
            || details.iter().any(|d| {
                let lower = d.to_ascii_lowercase();
                lower.contains("评价") || lower.contains("comment")
            })
    }

    pub async fn save_exam_draft(
        &self,
        cid: &str,
        task_id: &str,
        answers: quiz::model::Answers,
        questions: Vec<quiz::model::Question>,
    ) -> Result<(), String> {
        // 官网已提交的试卷不允许再保存草稿：后续写入会污染官网最终作答。
        // 验证码分支调用的是不带守卫的 `save_exam_draft_with_cancel`，不受影响。
        if self.paper_submitted(cid, task_id).await.unwrap_or(false) {
            return Err("试卷已提交，不能保存草稿或重复提交".into());
        }
        self.save_exam_draft_with_cancel(cid, task_id, answers, questions, &CancellationToken::new())
            .await
    }

    /// 与 `save_exam_draft` 相同，但复用调用方已有的取消令牌：提交流程被打断时
    /// 暂存请求也应一并取消，而不是另起一个不受控的令牌。
    pub async fn save_exam_draft_with_cancel(
        &self,
        cid: &str,
        task_id: &str,
        answers: quiz::model::Answers,
        questions: Vec<quiz::model::Question>,
        cancel: &CancellationToken,
    ) -> Result<(), String> {
        let client = self.client.read().unwrap().clone();
        let clean_tid = quiz::qa::sanitize_task_id(task_id);
        let fields = Self::exam_data_fields(&answers, &questions, None)?;
        let res = client
            .exam_save(Some(cid), clean_tid, &fields, &cancel)
            .await;

        if let Err(client::Error::Server(601, ref msg, ref details)) = res {
            // 601 is a generic validation error. Only auto-evaluate when the response
            // explicitly names a course-evaluation field; AFS/captcha or other missing
            // fields must not trigger a default five-star review. An empty detail list is
            // ambiguous, so we deliberately leave it alone as well.
            if Self::is_evaluation_601(msg, details) {
                let _ = self.auto_ensure_course_evaluated(cid).await;
                client
                    .exam_save(Some(cid), clean_tid, &fields, &cancel)
                    .await
                    .map_err(|e| format!("草稿保存失败: {}", e.message()))?;
                return Ok(());
            }
        }

        res.map(|_| ()).map_err(|e| format!("草稿保存失败: {}", e.message()))
    }

    pub async fn submit_exam(
        self: &Arc<Self>,
        cid: &str,
        task_id: &str,
        answers: quiz::model::Answers,
        questions: Vec<quiz::model::Question>,
    ) -> Result<String, String> {
        // 已提交试卷禁止重复提交；查询失败时放行，由官网接口给出最终判定。
        if self.paper_submitted(cid, task_id).await.unwrap_or(false) {
            return Err("试卷已提交，不能保存草稿或重复提交".into());
        }
        let cancel = CancellationToken::new();
        let client = self.client.read().unwrap().clone();
        let clean_tid = quiz::qa::sanitize_task_id(task_id);
        let fields = Self::exam_data_fields(&answers, &questions, Some("用户提交"))?;
        let mut res = client
            .exam_commit(Some(cid), clean_tid, &fields, &cancel)
            .await;

        if let Err(client::Error::Server(601, ref msg, ref details)) = res {
            if Self::is_evaluation_601(msg, details) {
                let _ = self.auto_ensure_course_evaluated(cid).await;
                res = client
                    .exam_commit(Some(cid), clean_tid, &fields, &cancel)
                    .await;
            }
        }

        // 人机验证（业务码 110/107）需要用户在官网完成验证码，先把答案暂存到官网，
        // 避免用户在官网重新作答；草稿保存失败只记日志，不掩盖真正的提交错误。
        if let Err(error) = &res {
            if error.is_captcha_required() {
                log::warn!("提交试卷需要人机验证（{}），尝试暂存答案草稿", error.message());
                if let Err(error) = self
                    .save_exam_draft_with_cancel(
                        cid,
                        task_id,
                        answers.clone(),
                        questions.clone(),
                        &cancel,
                    )
                    .await
                {
                    log::warn!("人机验证时暂存答案草稿失败: {error}");
                }
                // 草稿已尽量写入官网：打开官网答卷页会自动加载该草稿，用户只需完成验证码。
            }
        }

        let val = res.map_err(|e| format!("提交试卷失败: {}", e.message()))?;

        // 与官网窗口确认提交走同一套收尾：快照、刷新列表、增量入库、广播与事件。
        self.finalize_submitted_paper(cid, task_id, Some(answers), Some(questions))
            .await;

        let msg = text(&val["msg"]);
        Ok(if msg.is_empty() { "试卷已成功提交".into() } else { msg })
    }

    pub async fn heartbeat_exam(
        &self,
        cid: &str,
        task_id: &str,
    ) -> Result<bool, String> {
        let cancel = CancellationToken::new();
        let client = self.client.read().unwrap().clone();
        client
            .exam_heartbeat(cid, task_id, &cancel)
            .await
            .map_err(|e| format!("防作弊心跳异常: {e:?}"))
    }

    pub async fn list_quizzes(&self, cid: Option<&str>) -> Result<Vec<HomeworkTask>, String> {
        let cancel = CancellationToken::new();
        let client = self.client.read().unwrap().clone();
        let (courses, is_ready) = {
            let r = self.runtime.lock().unwrap();
            (r.snapshot.courses.clone(), r.snapshot.session == SessionStatus::Ready)
        };
        if !is_ready {
            return Err("请先登录 UOOC".into());
        }

        let target_courses: Vec<(String, String)> = if let Some(target_cid) = cid {
            let matched: Vec<(String, String)> = courses
                .into_iter()
                .filter(|c| c.id == target_cid)
                .map(|c| (c.id, c.title))
                .collect();
            if matched.is_empty() {
                vec![(target_cid.to_string(), String::new())]
            } else {
                matched
            }
        } else {
            courses
                .into_iter()
                .map(|c| (c.id, c.title))
                .collect()
        };

        let mut all_tasks = Vec::new();
        for (course_id, course_title) in target_courses {
            if let Ok(rows) = client.quiz_list(&course_id, &cancel).await {
                for row in rows {
                    let task_id = id(&row["task_id"])
                        .or_else(|| id(&row["id"]))
                        .or_else(|| id(&row["res_id"]))
                        .unwrap_or_default();
                    let q_id = id(&row["id"]).unwrap_or_else(|| task_id.clone());
                    let title = text(&row["title"]);
                    let title = if title.is_empty() {
                        text(&row["name"])
                    } else {
                        title
                    };
                    let start_time = text(&row["start_time"]);
                    let end_time = text(&row["end_time"]);
                    let status_text = text(&row["status"]);
                    let mut status_code = number(&row["status_code"]) as i32;
                    if status_code == 0 && (status_text == "已批改" || status_text == "已完成") {
                        status_code = 20;
                    }
                    let can_do = row["state"]["do"].as_bool().unwrap_or(false);
                    let can_view = row["state"]["view"].as_bool().unwrap_or(false);
                    let can_eval = row["state"]["eval"].as_bool().unwrap_or(false);
                    let chance = number(&row["chance"]) as u32;
                    let submit_count = number(&row["submit_count"]) as u32;
                    let score = row.get("score").and_then(|v| {
                        v.as_f64().or_else(|| {
                            v.as_str().and_then(|s| s.trim().parse::<f64>().ok())
                        })
                    });
                    let paper_id = id(&row["paper_id"]);
                    let chapter_text = text(&row["chapter_text"]);
                    let chapter_text = if chapter_text.is_empty() {
                        text(&row["chapter_name"])
                    } else {
                        chapter_text
                    };
                    let chapter_text = if chapter_text.is_empty() { None } else { Some(chapter_text) };
                    let section_text = text(&row["section_text"]);
                    let section_text = if section_text.is_empty() {
                        text(&row["section_name"])
                    } else {
                        section_text
                    };
                    let section_text = if section_text.is_empty() { None } else { Some(section_text) };
                    let res_id = id(&row["res_id"]).or_else(|| id(&row["resource_id"]));
                    let commit_time = text(&row["commit_time"]);
                    let commit_time = if commit_time.is_empty() { None } else { Some(commit_time) };
                    let do_time = text(&row["do_time"]);
                    let do_time = if do_time.is_empty() { None } else { Some(do_time) };

                    all_tasks.push(HomeworkTask {
                        id: q_id,
                        title,
                        cid: course_id.clone(),
                        course_name: course_title.clone(),
                        start_time,
                        end_time,
                        status: status_code,
                        status_text,
                        status_code,
                        can_do,
                        can_view,
                        can_eval,
                        chance,
                        submit_count,
                        score,
                        paper_id,
                        task_id,
                        has_eval: false,
                        eval_status: None,
                        chapter_text,
                        section_text,
                        res_id,
                        commit_time,
                        do_time,
                    });
                }
            }
        }
        Ok(all_tasks)
    }

    pub async fn list_homeworks(&self, cid: Option<&str>) -> Result<Vec<HomeworkTask>, String> {
        let cancel = CancellationToken::new();
        let client = self.client.read().unwrap().clone();
        let (courses, is_ready) = {
            let r = self.runtime.lock().unwrap();
            (r.snapshot.courses.clone(), r.snapshot.session == SessionStatus::Ready)
        };
        if !is_ready {
            return Err("请先登录 UOOC".into());
        }

        let target_courses: Vec<(String, String)> = if let Some(target_cid) = cid {
            let matched: Vec<(String, String)> = courses
                .into_iter()
                .filter(|c| c.id == target_cid)
                .map(|c| (c.id, c.title))
                .collect();
            if matched.is_empty() {
                vec![(target_cid.to_string(), String::new())]
            } else {
                matched
            }
        } else {
            courses
                .into_iter()
                .map(|c| (c.id, c.title))
                .collect()
        };

        let mut all_tasks = Vec::new();
        for (course_id, course_title) in target_courses {
            let has_eval = client.exist_eval(&course_id, &cancel).await.unwrap_or(false);
            if let Ok(rows) = client.homework_list(&course_id, &cancel).await {
                for row in rows {
                    let task_id = id(&row["task_id"])
                        .or_else(|| id(&row["id"]))
                        .unwrap_or_default();
                    let hw_id = id(&row["id"]).unwrap_or_else(|| task_id.clone());
                    let title = text(&row["title"]);
                    let title = if title.is_empty() {
                        text(&row["name"])
                    } else {
                        title
                    };
                    let start_time = text(&row["start_time"]);
                    let end_time = text(&row["end_time"]);
                    let status_text = text(&row["status"]);
                    let mut status_code = number(&row["status_code"]) as i32;
                    if status_code == 0 && (status_text == "已批改" || status_text == "已完成") {
                        status_code = 20;
                    }
                    let can_do = row["state"]["do"].as_bool().unwrap_or(false);
                    let can_view = row["state"]["view"].as_bool().unwrap_or(false);
                    let can_eval = row["state"]["eval"].as_bool().unwrap_or(false);
                    let chance = number(&row["chance"]) as u32;
                    let submit_count = number(&row["submit_count"]) as u32;
                    let score = row.get("score").and_then(|v| {
                        v.as_f64().or_else(|| {
                            v.as_str().and_then(|s| s.trim().parse::<f64>().ok())
                        })
                    });
                    let paper_id = id(&row["paper_id"]);
                    let eval_status = text(&row["eval_status"]);
                    let eval_status = if eval_status.is_empty() { None } else { Some(eval_status) };
                    let chapter_text = text(&row["chapter_text"]);
                    let chapter_text = if chapter_text.is_empty() {
                        text(&row["chapter_name"])
                    } else {
                        chapter_text
                    };
                    let chapter_text = if chapter_text.is_empty() { None } else { Some(chapter_text) };
                    let section_text = text(&row["section_text"]);
                    let section_text = if section_text.is_empty() {
                        text(&row["section_name"])
                    } else {
                        section_text
                    };
                    let section_text = if section_text.is_empty() { None } else { Some(section_text) };
                    let res_id = id(&row["res_id"]).or_else(|| id(&row["resource_id"]));
                    let commit_time = text(&row["commit_time"]);
                    let commit_time = if commit_time.is_empty() { None } else { Some(commit_time) };
                    let do_time = text(&row["do_time"]);
                    let do_time = if do_time.is_empty() { None } else { Some(do_time) };

                    all_tasks.push(HomeworkTask {
                        id: hw_id,
                        title,
                        cid: course_id.clone(),
                        course_name: course_title.clone(),
                        start_time,
                        end_time,
                        status: status_code,
                        status_text,
                        status_code,
                        can_do,
                        can_view,
                        can_eval,
                        chance,
                        submit_count,
                        score,
                        paper_id,
                        task_id,
                        has_eval: has_eval || can_eval,
                        eval_status,
                        chapter_text,
                        section_text,
                        res_id,
                        commit_time,
                        do_time,
                    });
                }
            }
        }
        Ok(all_tasks)
    }

    pub async fn match_paper_qa(
        &self,
        questions: Vec<quiz::model::Question>,
    ) -> Result<(quiz::model::Answers, Vec<quiz::model::Review>), String> {
        let qa_db = self.get_qa_db().await?;
        let (answers, reviews, _wrong, _matches) = crate::uooc::quiz::prematch::match_against_local_bank(
            &qa_db,
            &questions,
            None,
        )
        .await;
        Ok((answers, reviews))
    }

    /// 只读展示用：查询题库匹配结果，不写入缓存、不修改 quiz 运行状态。
    pub async fn qa_reviews_for_questions(
        &self,
        questions: Vec<quiz::model::Question>,
    ) -> Result<
        (
            quiz::model::Answers,
            Vec<quiz::model::Review>,
            quiz::model::Answers,
        ),
        String,
    > {
        let qa_db = self.get_qa_db().await?;
        let (answers, reviews, wrong_options, _matches) =
            crate::uooc::quiz::prematch::match_against_local_bank(&qa_db, &questions, None).await;
        Ok((answers, reviews, wrong_options))
    }

    pub async fn solve_paper_ai(
        &self,
        questions: Vec<quiz::model::Question>,
        wrong_map: std::collections::BTreeMap<String, Vec<String>>,
        qa_evidence: &[quiz::model::QaMatchEvidence],
    ) -> Result<(quiz::model::Answers, Vec<quiz::model::Review>), String> {
        let cancel = CancellationToken::new();
        let callback = |entry: &quiz::model::AiSessionEntry| {
            self.emit_ai_session(entry);
        };
        let (answers, reviews, _, err) = ai::generate(
            self,
            &questions,
            &wrong_map,
            &cancel,
            Some(&callback),
            qa_evidence,
        )
        .await;
        if let Some(e) = err {
            if answers.is_empty() && reviews.is_empty() {
                return Err(format!("AI 答题失败: {e}"));
            }
        }
        Ok((answers, reviews))
    }

    pub async fn solve_paper_ai_with_channel(
        &self,
        questions: Vec<quiz::model::Question>,
        wrong_map: std::collections::BTreeMap<String, Vec<String>>,
        channel: Option<tauri::ipc::Channel<quiz::model::AiSessionEntry>>,
        qa_evidence: &[quiz::model::QaMatchEvidence],
    ) -> Result<(quiz::model::Answers, Vec<quiz::model::Review>), String> {
        *self.ai_channel.lock().unwrap() = channel;
        let res = self.solve_paper_ai(questions, wrong_map, qa_evidence).await;
        let _ = self.ai_channel.lock().unwrap().take();
        res
    }

    pub async fn list_evals(&self, cid: Option<&str>) -> Result<Vec<PeerEvalTask>, String> {
        let cancel = CancellationToken::new();
        let client = self.client.read().unwrap().clone();
        let (courses, is_ready) = {
            let r = self.runtime.lock().unwrap();
            (r.snapshot.courses.clone(), r.snapshot.session == SessionStatus::Ready)
        };
        if !is_ready {
            return Err("请先登录 UOOC".into());
        }

        let target_courses: Vec<(String, String)> = if let Some(target_cid) = cid {
            courses
                .into_iter()
                .filter(|c| c.id == target_cid)
                .map(|c| (c.id, c.title))
                .collect()
        } else {
            courses
                .into_iter()
                .map(|c| (c.id, c.title))
                .collect()
        };

        let mut results = Vec::new();
        for (course_id, course_title) in target_courses {
            if let Ok(eval_rows) = client.eval_list(&course_id, &cancel).await {
                for item in eval_rows {
                    let tid = id(&item["tid"]).or_else(|| id(&item["task_id"])).unwrap_or_default();
                    let title = text(&item["title"]);
                    let title = if title.is_empty() { text(&item["name"]) } else { title };
                    let start_time = text(&item["start_time"]);
                    let end_time = text(&item["end_time"]);

                    let mut submissions = Vec::new();
                    if let Some(list) = item["sub_list"].as_array().or_else(|| item["eval_list"].as_array()) {
                        for sub in list {
                            let eval_id = id(&sub["eval_id"]).or_else(|| id(&sub["id"])).unwrap_or_default();
                            let student_task_id = id(&sub["student_task_id"]).or_else(|| id(&sub["tid"]));
                            let content = text(&sub["content"]);
                            let score = sub.get("score").and_then(|v| v.as_f64());
                            let comments = text(&sub["comments"]);
                            let comments = if comments.is_empty() { None } else { Some(comments) };
                            let is_evaluated = number(&sub["status"]) > 0.0 || score.is_some();
                            submissions.push(PeerSubmission {
                                eval_id,
                                student_task_id,
                                answers: Default::default(),
                                content,
                                score,
                                comments,
                                is_evaluated,
                            });
                        }
                    }

                    let completed_count = submissions.iter().filter(|s| s.is_evaluated).count() as u32;
                    let total_count = submissions.len() as u32;

                    results.push(PeerEvalTask {
                        cid: course_id.clone(),
                        tid,
                        title,
                        course_name: course_title.clone(),
                        start_time,
                        end_time,
                        total_count,
                        completed_count,
                        submissions,
                    });
                }
            }
        }
        Ok(results)
    }

    pub async fn submit_eval(
        &self,
        cid: &str,
        tid: &str,
        eval_id: &str,
        score: f64,
        comments: &str,
    ) -> Result<String, String> {
        let cancel = CancellationToken::new();
        let client = self.client.read().unwrap().clone();
        let res = client
            .submit_eval_score(cid, tid, eval_id, score, comments, &cancel)
            .await
            .map_err(|e| format!("提交互评失败: {e:?}"))?;
        let msg = text(&res["msg"]);
        Ok(if msg.is_empty() { "互评提交成功".into() } else { msg })
    }

    pub async fn generate_subjective(
        &self,
        stem: &str,
        context: Option<&str>,
        reference_examples: Vec<ai::ReferenceExample>,
        images: &[String],
    ) -> Result<String, String> {
        let cancel = CancellationToken::new();
        ai::generate_subjective_answer(self, stem, context, &reference_examples, images, &cancel)
            .await
    }

    /// 以当前 UOOC 会话打开独立官方网页窗口（注入返回按钮，不参与试卷提交检测）。
    pub async fn open_official_site(&self, parent: tauri::WebviewWindow) -> Result<(), String> {
        login::local_parent(&parent)?;
        let (account, epoch) = {
            let r = self.runtime.lock().unwrap();
            if r.snapshot.session != SessionStatus::Ready {
                return Err("请先登录 UOOC".into());
            }
            let a = r.snapshot.user.as_ref().ok_or("请先登录")?.id.clone();
            (a, r.epoch)
        };
        let _lease = self.native_session.clone().lock_owned().await;
        let current = || {
            let r = self.runtime.lock().unwrap();
            r.epoch == epoch && r.snapshot.session == SessionStatus::Ready
                && r.snapshot.user.as_ref().is_some_and(|u| u.id == account)
        };
        if !current() {
            return Err("会话已变化，请重试".into());
        }
        let jar = self.client().jar.clone();
        let restore = |view: tauri::WebviewWindow| async move {
            tauri::async_runtime::spawn_blocking(move || session::install(&view, &jar, false))
                .await
                .map_err(|_| "无法恢复 UOOC 会话")?
        };
        // Android CookieManager 在进程内共享。使用已就绪的父窗口完成恢复，
        // 避免对子 Activity 尚未挂载的 WebView 做同步 Cookie 操作。
        #[cfg(target_os = "android")]
        let initial = {
            restore(parent.clone()).await?;
            if !current() {
                return Err("会话已变化，请重试".into());
            }
            OFFICIAL_HOME
        };
        #[cfg(not(target_os = "android"))]
        let initial = "about:blank";
        let label = format!("uooc-official-{}", uuid::Uuid::new_v4());
        let builder = tauri::WebviewWindowBuilder::new(
            parent.app_handle(),
            &label,
            tauri::WebviewUrl::External(initial.parse().unwrap()),
        )
        .title("UOOC 官方网页");
        #[cfg(not(target_os = "android"))]
        let builder = desktop_browser(builder, parent.app_handle(), &label);
        #[cfg(target_os = "android")]
        let builder = builder
            .activity_name("FeatureActivity")
            .created_by_activity_name(parent.activity_name().map_err(|_| "无法确认父窗口")?);
        let window = builder.build().map_err(|_| "无法打开官方网页窗口")?;
        #[cfg(not(target_os = "android"))]
        if let Err(error) = restore(window.clone()).await {
            let _ = window.destroy();
            return Err(error);
        }
        {
            let mut r = self.runtime.lock().unwrap();
            if r.epoch != epoch || r.snapshot.session != SessionStatus::Ready
                || r.snapshot.user.as_ref().is_none_or(|u| u.id != account)
            {
                drop(r);
                let _ = window.destroy();
                return Err("会话已变化，请重试".into());
            }
            let mut target = PortalTarget::new(
                epoch, account, String::new(), String::new(), PortalKind::Task,
            );
            target.already_submitted = true;
            r.quiz_windows.insert(label.clone(), target);
        }
        #[cfg(not(target_os = "android"))]
        if window.navigate(OFFICIAL_HOME.parse().unwrap()).is_err() {
            self.runtime.lock().unwrap().quiz_windows.remove(&label);
            let _ = window.destroy();
            return Err("无法打开官方网页".into());
        }
        Ok(())
    }

    pub async fn task_portal(
        self: &Arc<Self>,
        parent: tauri::WebviewWindow,
        task_id: String,
    ) -> Result<(), String> {
        login::local_parent(&parent)?;
        let (account, epoch) = {
            let r = self.runtime.lock().unwrap();
            let a = r.snapshot.user.as_ref().ok_or("请先登录")?.id.clone();
            (a, r.epoch)
        };
        if task_id.trim().is_empty() {
            return Err("任务编号无效".into());
        }
        let cid = self.cid_for_task(&task_id).await?;
        let label = format!("uooc-task-{}", uuid::Uuid::new_v4());
        let builder = tauri::WebviewWindowBuilder::new(
            parent.app_handle(),
            &label,
            tauri::WebviewUrl::External("about:blank".parse().unwrap()),
        )
        .title("UOOC 官方试卷/任务页面")
        .initialization_script(PORTAL_BRIDGE);
        #[cfg(not(target_os = "android"))]
        let builder = desktop_browser(builder, parent.app_handle(), &label);
        #[cfg(target_os = "android")]
        let builder = builder
            .activity_name("FeatureActivity")
            .created_by_activity_name(parent.activity_name().map_err(|_| "无法确认父窗口")?);
        let window = builder.build().map_err(|_| "无法打开官方页面窗口")?;
        let copy = window.clone();
        let jar = self.client().jar.clone();
        let lease = self.native_session.clone().lock_owned().await;
        let installed = tauri::async_runtime::spawn_blocking(move || {
            let _lease = lease;
            session::install(&copy, &jar, false)
        })
        .await
        .unwrap_or_else(|_| Err("无法恢复会话".into()));
        if installed.is_err()
            || self.snapshot().user.as_ref().is_none_or(|u| u.id != account)
            || self.runtime.lock().unwrap().epoch != epoch
        {
            let _ = window.destroy();
            return Err("会话恢复失败或账户已变化".into());
        }
        // 打开时已提交的试卷是「查看答卷」：轮询与 URL 离开检查都不会再自动关闭窗口，
        // 否则用户刚打开官网就会被立即关掉。此查询需要在拿 runtime 锁之前完成。
        let already_submitted = self.paper_submitted(&cid, &task_id).await.unwrap_or(false);
        let target = {
            let mut r = self.runtime.lock().unwrap();
            if r.epoch != epoch || r.snapshot.session != SessionStatus::Ready {
                let _ = window.destroy();
                return Err("会话已变化，请重试".into());
            }
            let mut target = PortalTarget::new(
                epoch,
                account.clone(),
                cid.clone(),
                task_id.clone(),
                PortalKind::Task,
            );
            target.already_submitted = already_submitted;
            r.quiz_windows.insert(label.clone(), target.clone());
            target
        };
        // 官网答卷页会自动加载先前暂存的草稿；注入脚本负责提交时存草稿与回传作答。
        start_portal_poll(parent.app_handle(), label.clone(), target.clone());
        if !target.already_submitted {
            drive_portal(
                parent.app_handle().clone(),
                window.clone(),
                label.clone(),
                target,
            );
        }
        window
            .navigate(
                format!("https://www.uooc.net.cn/exam/{task_id}")
                    .parse()
                    .unwrap(),
            )
            .map_err(|_| "无法加载官方试卷".into())
    }
}

pub fn initialize(app: &tauri::AppHandle) -> Result<(), String> {
    let store = app.state::<UoocStore>();
    if store.service.get().is_some() {
        return Ok(());
    }
    let root = app
        .path()
        .app_data_dir()
        .map_err(|_| "无法找到 UOOC 数据目录")?
        .join("uooc");
    let service = Service::new(Some(app.clone()), store.credentials.clone(), root)?;
    store
        .service
        .set(service.clone())
        .map_err(|_| "UOOC 服务已经初始化")?;
    platform::initialize(&service);
    progress::start_updates(&service);
    tauri::async_runtime::spawn(async move {
        let _ = service.refresh().await;
    });
    Ok(())
}
pub fn service(app: &tauri::AppHandle) -> Result<Arc<Service>, String> {
    app.state::<UoocStore>()
        .service
        .get()
        .cloned()
        .ok_or("UOOC 服务尚未初始化".into())
}
pub fn window_closed(app: &tauri::AppHandle, label: &str) {
    if let Ok(service) = service(app) {
        // 必须在 quiz::window_closed 之前取出 target：后者会无条件摘除 quiz_windows[label]。
        let target = service
            .runtime
            .lock()
            .unwrap()
            .quiz_windows
            .get(label)
            .cloned();
        login::window_closed(&service, label);
        quiz::window_closed(&service, label);
        // 用户手动关闭官网答卷窗口时也要复核提交状态并做统一收尾，
        // 否则提交完成的事件与列表刷新不会送达软件侧。
        if let Some(target) = target {
            if !target.already_submitted && !target.task_id.is_empty() {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Ok(service) = crate::uooc::service(&app) {
                        if service
                            .paper_submitted(&target.cid, &target.task_id)
                            .await
                            .unwrap_or(false)
                        {
                            service
                                .finalize_submitted_paper(&target.cid, &target.task_id, None, None)
                                .await;
                        }
                    }
                });
            }
        }
    }
}

/// 官网提交完成后的统一收尾：注册表先摘除，保证轮询与 URL 离开检查只有一个胜者。
async fn finish_portal_submitted(app: tauri::AppHandle, label: String, target: PortalTarget) {
    let Ok(service) = service(&app) else {
        return;
    };
    {
        let mut runtime = service.runtime.lock().unwrap();
        if runtime.quiz_windows.remove(&label).is_none() {
            return;
        }
    }
    if target.kind == PortalKind::Quiz {
        // 与用户手动关闭测验窗口走同一条检查路径，避免自动关闭后后台任务仍在运行。
        quiz::check_portal_closed(&service, &target);
    }
    if let Some(window) = app.get_webview_window(&label) {
        let _ = window.destroy();
    }
    // 与应用内提交共用同一套收尾：刷新列表、增量入库、广播并推送 uooc-paper-submitted。
    service
        .finalize_submitted_paper(&target.cid, &target.task_id, None, None)
        .await;
    log::info!(
        "UOOC 官网试卷已提交，自动关闭窗口 {label}（任务 {}）",
        target.task_id
    );
}

/// 打开时就已提交的窗口只是「查看答卷」，不应轮询/自动关闭。
fn portal_should_poll(target: &PortalTarget) -> bool {
    !target.already_submitted
}

/// 在官网页面执行一段 JS 并把结果（JSON 文本）带回 Rust。
async fn portal_eval_json(window: tauri::WebviewWindow, js: String) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        if window
            .eval_with_callback(&js, move |raw| {
                let _ = tx.send(raw);
            })
            .is_err()
        {
            return None;
        }
        rx.recv_timeout(Duration::from_secs(3)).ok()
    })
    .await
    .ok()
    .flatten()
}

/// 等待官网答卷页就绪后，持续把页面上的作答改动回传给软件侧
/// （`uooc-portal-answers`）；用户点击官网「提交试卷」时，注入脚本会先存草稿并
/// 立即快照作答，Rust 通过 `takeSync` 拿到后立刻推送，保证提交内容与软件侧一致。
fn drive_portal(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    label: String,
    target: PortalTarget,
) {
    tauri::async_runtime::spawn(async move {
        for _ in 0..50 {
            if app.get_webview_window(&label).is_none() {
                return;
            }
            if portal_eval_json(
                window.clone(),
                "window.__SZU_UOOC_EXAM__ ? window.__SZU_UOOC_EXAM__.ready() : false".into(),
            )
            .await
            .as_deref()
                == Some("true")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1200)).await;
        }

        let emit = |answers: serde_json::Value| {
            let _ = app.emit(
                "uooc-portal-answers",
                serde_json::json!({
                    "cid": target.cid,
                    "taskId": target.task_id,
                    "answers": answers,
                }),
            );
        };

        // 实时同步：先取一次基线但不推送，避免「只是打开官网」就把草稿里的全部答案
        // 当成用户改动。
        let mut last = portal_eval_json(
            window.clone(),
            "window.__SZU_UOOC_EXAM__ ? window.__SZU_UOOC_EXAM__.read() : null".into(),
        )
        .await
        .filter(|raw| raw != "null")
        .unwrap_or_default();
        while app.get_webview_window(&label).is_some() {
            // 官网点击提交时的即时快照：优先取走，立刻同步。
            if let Some(raw) = portal_eval_json(
                window.clone(),
                "window.__SZU_UOOC_EXAM__ ? window.__SZU_UOOC_EXAM__.takeSync() : null".into(),
            )
            .await
            {
                if raw != "null" {
                    if let Ok(answers) = serde_json::from_str::<serde_json::Value>(&raw) {
                        emit(answers);
                    }
                }
            }
            if let Some(raw) = portal_eval_json(
                window.clone(),
                "window.__SZU_UOOC_EXAM__ ? window.__SZU_UOOC_EXAM__.read() : null".into(),
            )
            .await
            {
                if raw != "null" && raw != last {
                    last = raw.clone();
                    if let Ok(answers) = serde_json::from_str::<serde_json::Value>(&raw) {
                        emit(answers);
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
}

/// 官网窗口是否应在本次页面跳转后就地检查提交状态。
/// 已提交窗口只看不关；初始 about:blank 与仍在试卷页的 URL 都不触发。
fn page_load_should_check(target: &PortalTarget, url: &str) -> bool {
    !target.already_submitted
        && !url.starts_with("about:")
        && !is_exam_paper_url(url, &target.task_id)
        && !target.url_check_fired.swap(true, Ordering::SeqCst)
}
/// 打开时就已提交的「查看答卷」窗口不轮询，避免刚打开就被自动关闭。
fn start_portal_poll(app: &tauri::AppHandle, label: String, target: PortalTarget) {
    if !portal_should_poll(&target) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        for _ in 0..45 {
            tokio::time::sleep(Duration::from_secs(4)).await;
            if app.get_webview_window(&label).is_none() {
                break;
            }
            let Ok(service) = service(&app) else {
                break;
            };
            {
                let runtime = service.runtime.lock().unwrap();
                if runtime.epoch != target.epoch
                    || runtime
                        .snapshot
                        .user
                        .as_ref()
                        .is_none_or(|user| user.id != target.account)
                    || !runtime.quiz_windows.contains_key(&label)
                {
                    break;
                }
            }
            match service.paper_submitted(&target.cid, &target.task_id).await {
                Ok(true) => {
                    finish_portal_submitted(app.clone(), label.clone(), target.clone()).await;
                    break;
                }
                Ok(false) => {}
                Err(error) => log::debug!("UOOC 官网提交状态查询失败，稍后重试: {error}"),
            }
        }
    });
}

/// 官网窗口离开试卷页（例如跳到提交成功页）时，立即查一次 taskInfo 并自动关闭。
pub fn on_page_load(window: &tauri::Webview, payload: &tauri::webview::PageLoadPayload<'_>) {
    if !matches!(payload.event(), tauri::webview::PageLoadEvent::Started) {
        return;
    }
    let app = window.app_handle().clone();
    let Ok(service) = service(&app) else {
        return;
    };
    let Some(target) = service
        .runtime
        .lock()
        .unwrap()
        .quiz_windows
        .get(window.label())
        .cloned()
    else {
        return;
    };
    let url = payload.url().as_str();
    // about:blank 是窗口创建时的初始页，不能算「离开试卷页」；打开时已提交的窗口
    // 只是查看答卷，也不能在页面跳转后自动关闭。
    if !page_load_should_check(&target, url) {
        return;
    }
    let label = window.label().to_owned();
    tauri::async_runtime::spawn(async move {
        match service.paper_submitted(&target.cid, &target.task_id).await {
            Ok(true) => finish_portal_submitted(app.clone(), label, target).await,
            Ok(false) => {}
            Err(error) => log::debug!("UOOC 官网离开试卷页后查询提交状态失败: {error}"),
        }
    });
}

/// 设备同步：读取可同步的 UOOC 运行设置。
pub fn synced_settings(app: &tauri::AppHandle) -> Result<model::Settings, String> {
    Ok(service(app)?.snapshot().settings)
}

/// 设备同步：应用对端运行设置。走正常保存路径，包含持久化与广播。
pub fn apply_synced_settings(
    app: &tauri::AppHandle,
    settings: model::Settings,
) -> Result<(), String> {
    service(app)?.set_settings(settings)
}

/// 设备同步：UOOC AI 运行偏好写入安全存储后刷新运行时缓存。
pub fn reload_synced_ai(app: &tauri::AppHandle) -> Result<(), String> {
    service(app)?.reload_ai_prefs_from_store()
}

/// 设备同步：UOOC 是否处于服务端已验证的登录态。
pub fn is_logged_in(app: &tauri::AppHandle) -> bool {
    service(app)
        .map(|service| service.snapshot().session == SessionStatus::Ready)
        .unwrap_or(false)
}

/// 设备同步：写入对端登录态后，按正常登录流程重建客户端并立即验证。
pub fn reload_synced_session(app: &tauri::AppHandle) -> Result<(), String> {
    let service = service(app)?;
    service.apply_session_from_store()?;
    let refresh = service.clone();
    tauri::async_runtime::spawn(async move {
        let _ = refresh.refresh().await;
        refresh.full_qa_sync().await;
    });
    Ok(())
}

/// 设备同步：应用其它设备的全局退出。
///
/// 复用正常退出的运行时清理，但不打开登录窗口；原生 WebView cookie 尽力清理。
pub fn apply_synced_logout(app: &tauri::AppHandle) -> Result<(), String> {
    let service = service(app)?;
    let attempt;
    {
        let mut runtime = service.runtime.lock().map_err(|_| "UOOC 状态锁失败")?;
        runtime.epoch = runtime.epoch.wrapping_add(1);
        runtime.session_cancel.cancel();
        runtime.session_cancel = CancellationToken::new();
        Service::freeze(&mut runtime, TaskStatus::Stopped, "已在其它设备退出 UOOC 登录");
        checkin::cancel_locked(&mut runtime, &[], "已在其它设备退出 UOOC 登录");
        runtime.snapshot.progress.clear();
        runtime.snapshot.checkins.clear();
        for task in &mut runtime.snapshot.tasks {
            task.desired_running = false;
        }
        attempt = runtime.login.take();
        if let Some(attempt) = &attempt {
            attempt.token.cancel();
        }
        runtime.snapshot.session = SessionStatus::LoginRequired;
        runtime.snapshot.user = None;
        runtime.snapshot.courses.clear();
        runtime.snapshot.message = "已在其它设备退出 UOOC 登录".into();
        service.publish(&mut runtime);
    }
    let _ = service.sync_platform();
    if let Some(attempt) = attempt {
        if let Some(login) = app.get_webview_window(&attempt.label) {
            let _ = login.destroy();
        }
    }
    let old = service.client();
    *service.client.write().map_err(|_| "UOOC 客户端锁失败")? =
        Arc::new(Client::new(session::load(None)?)?);
    service.credentials.delete_uooc_session()?;
    let _ = szu_core::preferences::save(
        szu_core::preferences::UOOC_LOGIN_PENDING,
        &String::new(),
    );
    // 与正常退出一样清理 WebView 中的 UOOC cookie；没有主窗口时只依赖 vault 状态。
    let handle = app.clone();
    let jar = old.jar.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(window) = handle.get_webview_window("main") {
            if let Ok(native) = session::capture(&window) {
                let _ = session::install(&window, &native, true);
            }
            let _ = session::install(&window, &jar, true);
        }
    });
    Ok(())
}

/// 供同步模块调用的正常退出入口（`login` 模块保持私有）。
pub async fn logout(
    app: &tauri::AppHandle,
    window: tauri::WebviewWindow,
) -> Result<(), String> {
    login::logout(service(app)?, window).await
}

/// 设备同步：题库快照（全部题目 + 全部提交试卷）。
pub async fn qa_sync_snapshot(
    app: &tauri::AppHandle,
) -> Result<(Vec<quiz::qa::LocalBankQuestion>, Vec<quiz::qa::SubmittedPaperRecord>), String> {
    let service = service(app)?;
    let db = service.get_qa_db().await?;
    let questions = db.load_all_bank_questions().await?.into_values().collect();
    let papers = db.load_all_submitted_papers().await?;
    Ok((questions, papers))
}

/// 设备同步：写入对端题目。每条都会在本地重算向量特征，不接受对端提供的向量。
pub async fn qa_sync_apply_questions(
    app: &tauri::AppHandle,
    questions: Vec<quiz::qa::LocalBankQuestion>,
) -> Result<(), String> {
    let service = service(app)?;
    let db = service.get_qa_db().await?;
    for question in questions {
        let cid = (!question.cid.is_empty()).then(|| question.cid.clone());
        let tid = (!question.tid.is_empty()).then(|| question.tid.clone());
        db.upsert_bank_question(&question, cid.as_deref(), tid.as_deref())
            .await?;
    }
    Ok(())
}

/// 设备同步：写入对端试卷快照。
pub async fn qa_sync_apply_papers(
    app: &tauri::AppHandle,
    papers: Vec<quiz::qa::SubmittedPaperRecord>,
) -> Result<(), String> {
    let service = service(app)?;
    let db = service.get_qa_db().await?;
    for paper in papers {
        db.save_submitted_paper(&paper).await?;
    }
    Ok(())
}

/// 列表行是否表示已提交/已批改：`status_code >= 20` 或存在 `commit_time`。
/// 两者都来自官网任务列表（`home/task/{exam,homework,test}List`），是该接口
/// 表达学生提交状态的方式；不要改用 taskInfo 的 `status`（那是任务发布状态）。
fn assessment_row_submitted(row: &Value) -> bool {
    if number(&row["status_code"]) as i64 >= 20 {
        return true;
    }
    if !text(&row["commit_time"]).is_empty() {
        return true;
    }
    if !text(&row["submit_count"]).is_empty() && number(&row["submit_count"]) as i64 > 0 {
        return true;
    }
    matches!(text(&row["status"]).as_str(), "已批改" | "已完成" | "已提交")
}

/// 从缓存的任务列表判断某任务是否已提交；`None` 表示缓存中没有该任务。
fn assessment_submitted(assessments: &Assessments, task_id: &str) -> Option<bool> {
    assessments
        .exams
        .iter()
        .find(|task| task.task_id == task_id)
        .map(|task| task.status_code >= 20)
        .or_else(|| {
            assessments
                .homeworks
                .iter()
                .find(|task| task.task_id == task_id)
                .map(|task| task.status_code >= 20 || task.commit_time.is_some())
        })
}

/// 兼容旧兜底：只有 taskInfo.status >= 2 且调用方确认该字段确为提交态时才视为已提交。
fn task_info_submitted(value: &Value) -> bool {
    (number(&value["status"]) as i64) >= 2
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 官网试卷页的 URL 必须是 `/exam/{task_id}`；允许尾部斜杠与查询串。
fn is_exam_paper_url(url: &str, task_id: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    let path = parsed.path().trim_end_matches('/');
    path == format!("/exam/{task_id}")
}

impl Service {
    fn reload_ai_prefs_from_store(&self) -> Result<(), String> {
        let prefs = ai::Prefs::load(self.credentials.as_ref());
        *self.ai_prefs.lock().map_err(|_| "UOOC AI 设置锁失败")? = prefs;
        Ok(())
    }

    fn apply_session_from_store(self: &Arc<Self>) -> Result<(), String> {
        let raw = self.credentials.load_uooc_session()?;
        let jar = session::load(raw.as_deref())?;
        let client = Arc::new(Client::new(jar)?);
        *self
            .client
            .write()
            .map_err(|_| "UOOC 客户端锁失败")? = client;
        let mut runtime = self.runtime.lock().map_err(|_| "UOOC 状态锁失败")?;
        if runtime.login.is_none() {
            runtime.snapshot.user = None;
            runtime.snapshot.courses.clear();
            runtime.snapshot.session = SessionStatus::Checking;
            runtime.snapshot.message = "已从其它设备同步 UOOC 登录态，等待验证".into();
            runtime.session_cancel.cancel();
            runtime.session_cancel = CancellationToken::new();
            runtime.epoch = runtime.epoch.wrapping_add(1);
            self.publish(&mut runtime);
        }
        Ok(())
    }
}

#[cfg(test)]
mod checkin_tests;
#[cfg(test)]
mod progress_tests;
#[cfg(test)]
mod tests;
