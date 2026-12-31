mod academic;
pub use academic::TrainingPlan;
mod cache;
mod calendar;
pub mod campus;
mod captcha;
mod captcha_flow;
pub mod catalog;
pub mod catalog_reviews;
mod client;
pub mod commands;
pub use commands::Action;
mod contract;
mod ehall;
pub mod evaluation;
mod exams;
mod grades;
#[cfg(target_os = "linux")]
mod linux_cookies;
mod live;
mod maintenance;
pub mod migrations;
pub mod model;
mod official;
pub mod peers;
mod plan;
mod platform;
pub mod portal;
mod protocol;
mod school_cookies;
pub mod session;
#[cfg(test)]
mod tests;
use model::*;
use protocol::{Error, Failure, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tauri::{Emitter, Listener, Manager};

const EXAMS_CACHE_TTL_MS: i64 = 30 * 60 * 1000;
const PENDING_TIMEOUT_MS: i64 = 60_000;
const ACADEMIC_RECALCULATION_TIMEOUT_MS: i64 = 180_000;
const RESTART_RETRY_BASE_MS: i64 = 10_000;
const RESTART_RETRY_MAX_MS: i64 = 30_000;
const LOGIN_CAPTCHA_ATTEMPTS: usize = 3;
const LOGIN_CAPTCHA_RETRY_DELAY_MS: u64 = 300;
const RESTART_WINDOW_MS: i64 = 10 * 60 * 1000;
const RECENT_ADMISSION: Duration = Duration::from_secs(20);

fn admission_is_recent(state: &Snapshot, checked_at: Option<Instant>, now: Instant) -> bool {
    state.can_select()
        && checked_at.is_some_and(|at| now.saturating_duration_since(at) < RECENT_ADMISSION)
}

fn restart_retry_delay_ms(attempt: u32) -> i64 {
    RESTART_RETRY_BASE_MS
        .saturating_mul(1_i64 << attempt.min(2))
        .min(RESTART_RETRY_MAX_MS)
}

fn academic_recalculation_stale(at: i64, now: i64) -> bool {
    now.saturating_sub(at) >= ACADEMIC_RECALCULATION_TIMEOUT_MS
}

fn pending_expired(pending: &PendingWrite, now: i64) -> bool {
    pending.sent_at > 0 && now.saturating_sub(pending.sent_at) >= PENDING_TIMEOUT_MS
}

fn task_index(s: &Snapshot, id: &str) -> Option<usize> {
    s.tasks.iter().position(|t| t.id == id)
}

fn task_by_id<'a>(s: &'a Snapshot, id: &str) -> Option<&'a Task> {
    task_index(s, id).map(|index| &s.tasks[index])
}

fn write_ready(
    s: &Snapshot,
    student: &str,
    mode: Mode,
    shared_generation: u64,
    client_generation: u64,
    task_id: &str,
) -> Option<usize> {
    if !s.running
        || s.context.student != student
        || s.mode != mode
        || shared_generation != client_generation
        || s.context.batch.is_empty()
    {
        return None;
    }
    let index = task_index(s, task_id)?;
    let task = &s.tasks[index];
    (task.active() && task.pending.is_none() && task.started_at.is_none_or(|at| at <= now_ms()))
        .then_some(index)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ProcessTarget {
    Plan,
    Task(String),
}

fn plan_pending_reached(change: &plan::Change, selected: &[Course]) -> bool {
    let selected_course = selected.iter().find(|course| course.id == change.course.id);
    if change.drop {
        selected_course.is_none()
    } else {
        selected_course.is_some_and(|course| {
            (change.course.rank.is_none() || course.rank == change.course.rank)
                && plan::same_test_ids(course, &change.course)
        })
    }
}

fn task_pending_reached(task: &Task, selected: &[Course]) -> bool {
    let Some(pending) = &task.pending else {
        return false;
    };
    let present = selected.iter().any(|course| course.id == pending.class_id);
    present != pending.dropping
}

fn blocked_by_selected_course(task: &Task, selected: &[Course]) -> bool {
    task.pending.is_none()
        && task.old_course.is_none()
        && !matches!(task.phase, Phase::Completed | Phase::Stopped)
        && selected
            .iter()
            .any(|course| plan::competes(course, &task.course))
}

fn process_target(snapshot: &Snapshot, selected: &[Course]) -> Option<ProcessTarget> {
    let mut target = None;
    let mut accepted = false;
    if snapshot
        .plan
        .pending
        .as_ref()
        .is_some_and(|change| !plan_pending_reached(change, selected))
    {
        target = Some(ProcessTarget::Plan);
        accepted = snapshot.plan.pending_accepted;
    }
    for task in &snapshot.tasks {
        let Some(pending) = &task.pending else {
            continue;
        };
        if task_pending_reached(task, selected) {
            continue;
        }
        if target.is_some() {
            return None;
        }
        target = Some(ProcessTarget::Task(task.id.clone()));
        accepted = pending.accepted;
    }
    if accepted {
        target
    } else {
        None
    }
}

fn manual_batch_row<'a>(
    snapshot: &Snapshot,
    student: &str,
    batches: &'a [Value],
) -> Option<&'a Value> {
    if !snapshot.manual_batch
        || snapshot.context.student != student
        || snapshot.context.term.is_empty()
    {
        return None;
    }
    batches.iter().find(|batch| {
        let code = protocol::text(&batch["code"]);
        let term = protocol::field(batch, &["schoolTerm", "schoolTermCode"]);
        code == snapshot.context.batch && !term.is_empty() && term == snapshot.context.term
    })
}

fn manual_batch_read_only(snapshot: &Snapshot) -> bool {
    snapshot.manual_batch && (snapshot.closed || snapshot.admission != Admission::Ready)
}

fn can_switch_context(snapshot: &Snapshot) -> bool {
    manual_batch_read_only(snapshot)
        || (snapshot.plan.pending.is_none()
            && !snapshot.tasks.iter().any(|task| task.pending.is_some()))
}

pub(super) fn query_scope_current(
    snapshot: &Snapshot,
    context: &Context,
    mode: Mode,
    student: &str,
) -> bool {
    context.student == student && snapshot.context == *context && snapshot.mode == mode
}

fn ensure_batch_writable(snapshot: &Snapshot) -> Result<()> {
    if manual_batch_read_only(snapshot) {
        Err(Error::new(Failure::Business, "当前手动浏览的批次为只读"))
    } else {
        Ok(())
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[derive(Default)]
struct ResumeAfterAuth(Mutex<Option<String>>);

impl ResumeAfterAuth {
    fn mark(&self, student: &str) {
        *self.0.lock().unwrap() = Some(student.to_owned());
    }

    fn is_for(&self, student: &str) -> bool {
        self.0.lock().unwrap().as_deref() == Some(student)
    }

    fn take_for(&self, student: &str) -> bool {
        let mut pending = self.0.lock().unwrap();
        if pending.as_deref() == Some(student) {
            *pending = None;
            true
        } else {
            false
        }
    }

    fn clear(&self) {
        *self.0.lock().unwrap() = None;
    }
}

pub struct Store(pub Arc<Service>);
pub struct Service {
    app: tauri::AppHandle,
    credentials: szu_core::storage::SharedCredentialStore,
    operation: Mutex<()>,
    state: Mutex<Snapshot>,
    cache: Mutex<cache::Cache>,
    secrets: Mutex<session::Secrets>,
    challenge: Mutex<Option<(client::Client, String)>>,
    captcha_flows: Mutex<HashMap<String, captcha_flow::Flow>>,
    next_tick: AtomicI64,
    live_views: Mutex<HashMap<String, i64>>,
    next_live: AtomicI64,
    admission_checked_at: Mutex<Option<Instant>>,
    resume_after_auth: ResumeAfterAuth,
    restart_attempt: AtomicU32,
    restart_retry_at: AtomicI64,
    restart_started_at: AtomicI64,
    restart_armed: AtomicBool,
    exams_failed: AtomicBool,
    exams_operation: Mutex<()>,
    current_exams: Mutex<Option<model::ExamReport>>,
    generation: AtomicU64,
    login_attempt: Mutex<Option<String>>,
    creating_session: AtomicBool,
    shared_sessions: Mutex<HashMap<Mode, session::SharedSchool>>,
    session_serial: AtomicU64,
    official_windows: Mutex<HashMap<Mode, String>>,
    official_opener: tokio::sync::Mutex<()>,
    pub state_subscribers: szu_core::ipc_channel::SubscriberPool<EnrollmentDeltaEvent>,
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum EnrollmentDeltaEvent {
    Initial(Box<Snapshot>),
    Snapshot(Box<Snapshot>),
}
pub fn initialize(
    app: &tauri::AppHandle,
    credentials: szu_core::storage::SharedCredentialStore,
) -> std::result::Result<(), String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|_| "无法确定选课数据目录")?;
    std::fs::create_dir_all(&dir).map_err(|_| "无法创建选课目录")?;
    let service = Arc::new(Service {
        app: app.clone(),
        credentials,
        operation: Mutex::new(()),
        state: Mutex::new(Snapshot::default()),
        cache: Mutex::new(cache::Cache::open(&dir.join("academic.sqlite"))?),
        secrets: Mutex::new(session::Secrets::default()),
        challenge: Mutex::new(None),
        captcha_flows: Mutex::new(HashMap::new()),
        next_tick: AtomicI64::new(0),
        live_views: Mutex::new(HashMap::new()),
        next_live: AtomicI64::new(0),
        admission_checked_at: Mutex::new(None),
        resume_after_auth: ResumeAfterAuth::default(),
        restart_attempt: AtomicU32::new(0),
        restart_retry_at: AtomicI64::new(0),
        restart_started_at: AtomicI64::new(0),
        restart_armed: AtomicBool::new(false),
        exams_failed: AtomicBool::new(false),
        exams_operation: Mutex::new(()),
        current_exams: Mutex::new(None),
        generation: AtomicU64::new(1),
        login_attempt: Mutex::new(None),
        creating_session: AtomicBool::new(false),
        shared_sessions: Mutex::new(HashMap::new()),
        session_serial: AtomicU64::new(chrono::Utc::now().timestamp_millis() as u64),
        official_windows: Mutex::new(HashMap::new()),
        official_opener: tokio::sync::Mutex::new(()),
        state_subscribers: szu_core::ipc_channel::SubscriberPool::new(),
    });
    platform::initialize(&service);
    app.manage(Store(service.clone()));
    evaluation::initialize(app);
    let auth_owner = Arc::downgrade(&service);
    app.listen("auth-state-changed", move |_| {
        let Some(service) = auth_owner.upgrade() else {
            return;
        };
        std::thread::spawn(move || {
            let current = service
                .credentials
                .load_profile()
                .ok()
                .flatten()
                .map(|p| p.student_id);
            if current.as_deref() != Some(service.snapshot().context.student.as_str()) {
                for label in service
                    .official_windows
                    .lock()
                    .unwrap()
                    .drain()
                    .map(|(_, l)| l)
                {
                    if let Some(w) = service.app.get_webview_window(&label) {
                        let _ = w.destroy();
                    }
                }
            }
        });
    });
    let weak = Arc::downgrade(&service);
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(100));
        let Some(s) = weak.upgrade() else {
            break;
        };
        if let Err(e) = s.tick() {
            s.recover_tick(e);
        }
    });
    let weak = Arc::downgrade(&service);
    std::thread::spawn(move || {
        let mut cadence = maintenance::Cadence::new(
            std::time::Instant::now(),
            szu_core::activity::interval(
                Some("enrollment"),
                Duration::from_secs(60),
                Duration::from_secs(300),
                Duration::from_secs(1800),
            ),
        );
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let Some(s) = weak.upgrade() else {
                break;
            };
            // 选课任务运行时保持 60 秒保活；否则按页面/前后台分档。
            let interval = if s.state.lock().unwrap().running {
                Duration::from_secs(60)
            } else {
                szu_core::activity::interval(
                    Some("enrollment"),
                    Duration::from_secs(60),
                    Duration::from_secs(300),
                    Duration::from_secs(1800),
                )
            };
            let now = std::time::Instant::now();
            cadence.clamp(now, interval);
            s.tick_live();
            if cadence.due(now, interval) {
                s.keepalive();
            }
        }
    });
    Ok(())
}
impl Service {
    fn keepalive(&self) {
        let Ok(_operation) = self.operation.try_lock() else {
            return;
        };
        let before = self.snapshot();
        if !before.logged_in || before.authentication != Authentication::Authenticated {
            return;
        }
        if self
            .credentials
            .load_profile()
            .ok()
            .flatten()
            .is_none_or(|p| p.student_id != before.context.student)
        {
            return;
        }
        let Ok(shared) = self.shared_client(before.mode) else {
            return;
        };
        if shared.logged_out || shared.client.token.is_empty() {
            return;
        }
        let selected = maintenance::selected_probe(&before, uuid::Uuid::new_v4().as_bytes()[0]);
        let result = shared.client.keepalive(selected);
        let current_account = self
            .credentials
            .load_profile()
            .ok()
            .flatten()
            .map(|p| p.student_id);
        let sessions = self.shared_sessions.lock().unwrap();
        if sessions
            .get(&before.mode)
            .is_none_or(|v| v.generation != shared.generation || v.logged_out)
        {
            return;
        }
        let mut state = self.state.lock().unwrap();
        if state.context.student != before.context.student || state.mode != before.mode {
            return;
        }
        if let Err(error) = result {
            if maintenance::applies(
                &before,
                &state,
                shared.generation,
                shared.generation,
                false,
                current_account.as_deref(),
                error.kind.clone(),
            ) {
                state.admission_failure(&error);
                state.running = false;
            } else {
                return;
            }
        } else {
            drop(state);
            drop(sessions);
            let _ = self.save_shared_cookies();
            return;
        }
        drop(state);
        drop(sessions);
        self.enter_restart_window("选课会话已失效，等待系统重启恢复");
    }

    fn enter_restart_window(&self, message: &str) {
        let mut s = self.state.lock().unwrap();
        let changed = !s.running || s.message != message;
        if !s.tasks.iter().any(Task::active) {
            drop(s);
            self.pause(message);
            return;
        }
        s.running = true;
        s.message = message.into();
        drop(s);
        let now = now_ms();
        if !self.restart_armed.swap(true, Ordering::SeqCst) {
            self.restart_attempt.store(0, Ordering::SeqCst);
            self.restart_started_at.store(now, Ordering::SeqCst);
        }
        let retry_at = self.restart_retry_at.load(Ordering::SeqCst);
        let retry_at = if retry_at <= now {
            let next = now + RESTART_RETRY_BASE_MS;
            self.restart_retry_at.store(next, Ordering::SeqCst);
            next
        } else {
            retry_at
        };
        self.next_tick.store(retry_at, Ordering::SeqCst);
        if changed {
            self.publish();
        }
    }

    fn restart_retry(&self) -> bool {
        if !self.restart_armed.load(Ordering::SeqCst) {
            return false;
        }
        let now = now_ms();
        if now - self.restart_started_at.load(Ordering::SeqCst) >= RESTART_WINDOW_MS {
            self.pause("选课系统重启超时，请手动登录后继续任务");
            return false;
        }
        if now < self.restart_retry_at.load(Ordering::SeqCst) {
            self.next_tick.store(now + 1000, Ordering::SeqCst);
            return true;
        }
        let profile = match self.identity() {
            Ok(p) => p,
            Err(e) => {
                self.pause(&e.message);
                return false;
            }
        };
        let attempt = self.restart_attempt.fetch_add(1, Ordering::SeqCst);
        let delay = restart_retry_delay_ms(attempt);
        self.restart_retry_at.store(now + delay, Ordering::SeqCst);
        self.next_tick.store(now + delay, Ordering::SeqCst);
        match self.login() {
            Ok(()) => match self.client(false) {
                Ok(c) => {
                    let _ = self.refresh_context(&c, &profile.student_id);
                    if self.snapshot().can_select() {
                        self.finish_restart_window(&profile.student_id, c.mode);
                    } else {
                        let message = self.snapshot().admission_message;
                        self.message(if message.is_empty() {
                            "系统初始化中，等待恢复后继续抢课"
                        } else {
                            &message
                        });
                    }
                }
                Err(e) => self.message(&e.message),
            },
            Err(e) => {
                if e.kind == Failure::Needs2fa {
                    self.pause("需2FA验证，完成认证后继续任务");
                    self.resume_after_auth.mark(&profile.student_id);
                } else if e.kind == Failure::CaptchaRequired {
                    self.pause(&e.message);
                    self.resume_after_auth.mark(&profile.student_id);
                } else if matches!(e.kind, Failure::Permanent | Failure::Business) {
                    self.pause(&e.message);
                } else {
                    self.message(&e.message);
                }
            }
        }
        true
    }

    fn finish_restart_window(&self, student: &str, mode: Mode) -> bool {
        let now = now_ms();
        let c = match self.client(false) {
            Ok(c) => c,
            Err(e) => {
                self.recover_tick(e);
                return false;
            }
        };
        if let Err(e) = self.reconcile(&c) {
            self.recover_tick(e);
            return false;
        }
        let mut s = self.state.lock().unwrap();
        if s.context.student != student || s.mode != mode {
            return false;
        }
        s.running = true;
        for t in &mut s.tasks {
            if t.active() {
                t.next_at = now;
            }
        }
        s.message = "选课系统已恢复，正在按新容量重新抢课".into();
        drop(s);
        self.restart_armed.store(false, Ordering::SeqCst);
        self.restart_attempt.store(0, Ordering::SeqCst);
        self.restart_retry_at.store(0, Ordering::SeqCst);
        self.restart_started_at.store(0, Ordering::SeqCst);
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let active = self.snapshot().tasks.iter().filter(|t| t.active()).count();
        if active > 0 {
            let _ = platform::running(active, generation);
        }
        self.next_tick.store(now, Ordering::SeqCst);
        let _ = self.persist();
        self.publish();
        true
    }

    fn recover_tick(&self, e: Error) {
        self.message(&e.message);
        self.next_tick.store(
            chrono::Utc::now().timestamp_millis() + 10000,
            Ordering::SeqCst,
        );
        if !self.snapshot().running {
            return;
        }
        if matches!(
            e.kind,
            Failure::Session
                | Failure::Initializing
                | Failure::Network
                | Failure::Forbidden
                | Failure::Throttled
        ) {
            if !self.restart_armed.load(Ordering::SeqCst)
                && self
                    .shared_client(self.snapshot().mode)
                    .ok()
                    .is_some_and(|s| s.logged_out)
            {
                self.pause("已从学校官网退出登录，请手动登录后继续");
                return;
            }
            self.enter_restart_window("选课系统重启中，等待恢复后继续抢课");
            return;
        }
        if e.kind == Failure::Business {
            if let Ok(_operation) = self.operation.try_lock() {
                if let Ok(client) = self.client(false) {
                    let student = self.snapshot().context.student;
                    let _ = self.refresh_context(&client, &student);
                }
            }
        }
        if e.kind == Failure::AdmissionRestricted {
            self.pause(&e.message);
            return;
        }
        if e.kind == Failure::Needs2fa {
            self.pause("需2FA验证，完成认证后继续任务");
            self.resume_after_auth
                .mark(&self.snapshot().context.student);
        }
    }
    fn snapshot(&self) -> Snapshot {
        self.state.lock().unwrap().clone()
    }
    fn publish(&self) {
        let snapshot = self.snapshot();
        self.state_subscribers
            .broadcast(&EnrollmentDeltaEvent::Snapshot(Box::new(snapshot.clone())));
        let _ = self.app.emit("enrollment-update", snapshot);
    }
    fn message(&self, message: &str) {
        let mut state = self.state.lock().unwrap();
        if state.message == message {
            return;
        }
        state.message = message.into();
        drop(state);
        self.publish();
        if message.contains("需2FA") || message.contains("已暂停") || message.contains("任务已完成")
        {
            let payload = szu_core::notification::NotificationPayload::new(
                szu_core::notification::NotificationCategory::Enrollment,
                "选课任务",
                message,
            )
            .route("/study/enrollment")
            .action_label("查看任务");
            szu_core::notification::notify(&self.app, payload);
        }
    }
    fn set_recalculation(&self, at: Option<i64>) -> Result<()> {
        self.state.lock().unwrap().academic_recalculation = at;
        self.persist()?;
        self.publish();
        Ok(())
    }

    fn persist(&self) -> Result<()> {
        self.save_shared_cookies()?;
        let s = self.snapshot();
        let scope = serde_json::to_string(&s.context)
            .map_err(|_| Error::new(Failure::Protocol, "选课范围无效"))?;
        self.cache
            .lock()
            .unwrap()
            .workspace(&s.context.student, &scope, &s)
            .map_err(Error::from)?;
        Ok(())
    }
    fn identity(&self) -> Result<szu_core::auth::model::StoredAccountProfile> {
        let profile = self
            .credentials
            .load_profile()
            .map_err(Error::from)?
            .ok_or_else(|| Error::new(Failure::Session, "请先登录应用账户"))?;
        if self.state.lock().unwrap().context.student != profile.student_id {
            self.switch_account(&profile.student_id)?;
        }
        Ok(profile)
    }

    fn switch_account(&self, student: &str) -> Result<()> {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.resume_after_auth.clear();
        self.restart_armed.store(false, Ordering::SeqCst);
        self.restart_attempt.store(0, Ordering::SeqCst);
        self.restart_retry_at.store(0, Ordering::SeqCst);
        self.restart_started_at.store(0, Ordering::SeqCst);
        portal::cancel_for_account(self, student);
        let mut state: Snapshot = self
            .cache
            .lock()
            .unwrap()
            .get(student, "workspace", "latest")
            .map_err(Error::from)?
            .unwrap_or_default();
        state.context.student = student.to_owned();
        state.running = false;
        state.logged_in = false;
        state.authentication = Authentication::Unknown;
        state.admission = Admission::Unchecked;
        state.admission_message.clear();
        for label in self
            .official_windows
            .lock()
            .unwrap()
            .drain()
            .map(|(_, v)| v)
        {
            if let Some(w) = self.app.get_webview_window(&label) {
                let _ = w.destroy();
            }
        }
        self.shared_sessions.lock().unwrap().clear();
        self.session_serial.fetch_add(1, Ordering::SeqCst);
        let mut secrets: session::Secrets = self
            .credentials
            .load_academic_sessions()
            .map_err(Error::from)?
            .map(|s| {
                serde_json::from_str(&s)
                    .map_err(|_| Error::new(Failure::Protocol, "保存的认证数据损坏"))
            })
            .transpose()?
            .unwrap_or_default();
        secrets.validate_cookie_snapshots().map_err(Error::from)?;
        if secrets.student != student {
            secrets = session::Secrets {
                student: student.to_owned(),
                ..Default::default()
            };
        }
        *self.secrets.lock().unwrap() = secrets;
        let current_exams = state
            .exams
            .clone()
            .filter(|report| state.context.term.is_empty() || report.term_id == state.context.term);
        *self.state.lock().unwrap() = state;
        *self.current_exams.lock().unwrap() = current_exams;
        *self.challenge.lock().unwrap() = None;
        self.exams_failed.store(false, Ordering::Release);
        let _ = platform::running(0, self.generation.load(Ordering::SeqCst));
        Ok(())
    }
    fn save_client(&self, c: &client::Client) -> Result<()> {
        if self
            .credentials
            .load_profile()
            .map_err(Error::from)?
            .is_none_or(|p| p.student_id != c.student)
        {
            return Err(Error::new(Failure::Permanent, "账户已切换，未导入旧会话"));
        }
        let gateway_seed = self.secrets.lock().unwrap().vpn.clone();
        let mut sessions = self.shared_sessions.lock().unwrap();
        if sessions
            .get(&c.mode)
            .is_some_and(|current| c.generation != 0 && current.generation != c.generation)
        {
            return Err(Error::new(
                Failure::Session,
                "会话已更新，已取消过时的登录结果",
            ));
        }
        let generation = self.session_serial.fetch_add(1, Ordering::SeqCst) + 1;
        let mut promoted = c.clone();
        promoted.generation = generation;
        sessions.insert(
            c.mode,
            session::SharedSchool {
                client: promoted,
                generation,
                gateway_seed,
                logged_out: false,
            },
        );
        drop(sessions);
        {
            let mut state = self.state.lock().unwrap();
            if state.mode == c.mode {
                state.authenticated();
                state.admission = Admission::Unchecked;
                state.admission_message.clear();
            }
        }
        self.save_shared_cookies()?;
        self.publish();
        Ok(())
    }
    fn save_shared_cookies(&self) -> Result<()> {
        let clients: Vec<_> = self
            .shared_sessions
            .lock()
            .unwrap()
            .values()
            .cloned()
            .collect();
        let mut secrets = self.secrets.lock().unwrap();
        let mut changed = false;
        for shared in clients {
            let raw = session::serialize(&shared.client.jar)?;
            if shared.client.mode == Mode::Webvpn && !shared.logged_out {
                let gateway = session::gateway_only(&shared.client.jar)?;
                if secrets.vpn != gateway {
                    secrets.vpn = gateway;
                    changed = true;
                }
            }

            let session::Secrets {
                campus,
                campus_token,
                webvpn,
                webvpn_token,
                ..
            } = &mut *secrets;
            let (cookies, token) = match shared.client.mode {
                Mode::Campus => (campus, campus_token),
                Mode::Webvpn => (webvpn, webvpn_token),
            };
            if *cookies != raw || *token != shared.client.token {
                *cookies = raw;
                *token = shared.client.token;
                changed = true;
            }
        }
        if changed {
            self.credentials
                .save_academic_sessions(
                    &serde_json::to_string(&*secrets)
                        .map_err(|_| Error::new(Failure::Protocol, "认证编码失败"))?,
                )
                .map_err(Error::from)?;
        }
        Ok(())
    }
    fn shared_client(&self, mode: Mode) -> Result<session::SharedSchool> {
        let gateway_seed = self.secrets.lock().unwrap().vpn.clone();
        if let Some(shared) = self.shared_sessions.lock().unwrap().get_mut(&mode) {
            if mode == Mode::Webvpn && shared.gateway_seed != gateway_seed {
                session::merge(&shared.client.jar, session::jar(&gateway_seed)?.as_ref())?;
                shared.gateway_seed = gateway_seed;
            }
            return Ok(shared.clone());
        }
        let mut client = client::Client::new(&self.secrets.lock().unwrap(), mode, false)?;
        let generation = self.session_serial.fetch_add(1, Ordering::SeqCst) + 1;
        client.generation = generation;
        let shared = session::SharedSchool {
            client,
            generation,
            gateway_seed,
            logged_out: false,
        };
        Ok(self
            .shared_sessions
            .lock()
            .unwrap()
            .entry(mode)
            .or_insert(shared)
            .clone())
    }
    fn client(&self, fresh: bool) -> Result<client::Client> {
        let mode = self.snapshot().mode;
        if fresh {
            let generation = self.shared_client(mode)?.generation;
            let mut client = client::Client::new(&self.secrets.lock().unwrap(), mode, true)?;
            client.generation = generation;
            Ok(client)
        } else {
            Ok(self.shared_client(mode)?.client)
        }
    }
    fn record_admission_error(&self, error: &Error) -> Result<()> {
        self.state.lock().unwrap().admission_failure(error);
        if error.kind == Failure::Initializing {
            self.schedule_admission_retry();
        }
        if error.kind == Failure::AdmissionRestricted && self.snapshot().running {
            self.pause("当前选课准入受限，已暂停任务");
        }
        self.persist()?;
        self.publish();
        Ok(())
    }
    fn require_admission(&self) -> Result<()> {
        let s = self.snapshot();
        if s.authentication != Authentication::Authenticated {
            return Err(Error::new(Failure::Session, "请先登录选课系统"));
        }
        if s.admission != Admission::Ready {
            let kind = match s.admission {
                Admission::Restricted => Failure::AdmissionRestricted,
                Admission::Initializing => Failure::Initializing,
                _ => Failure::Network,
            };
            return Err(Error::new(
                kind,
                if s.admission_message.is_empty() {
                    "尚未确认当前批次可选课".into()
                } else {
                    s.admission_message
                },
            ));
        }
        Ok(())
    }
    fn require_writable_batch(&self) -> Result<()> {
        self.require_admission()?;
        ensure_batch_writable(&self.snapshot())
    }
    fn check_admission(&self, c: &client::Client, student: &str) -> Result<()> {
        if !self.snapshot().can_select() {
            self.refresh_context(c, student)?;
        }
        self.require_admission()
    }
    /// 当前教务学期（如 `2026-2027-1`），课表模块用它确定 `XNXQDM`。
    pub fn context_term(&self) -> String {
        self.snapshot().context.term
    }

    /// 已缓存的成绩与 GPA；尚未查询过时为空，读取不会访问学校接口。
    pub fn grades(&self) -> Option<model::GradeReport> {
        self.snapshot().grades
    }

    /// 已缓存的考试安排（优先当前学期）；尚未查询过时为空，读取不会访问学校接口。
    pub fn exams(&self) -> Option<model::ExamReport> {
        self.current_exams().or_else(|| self.snapshot().exams)
    }

    fn current_exams(&self) -> Option<model::ExamReport> {
        if let Some(report) = self.current_exams.lock().unwrap().clone() {
            return Some(report);
        }
        let snapshot = self.snapshot();
        snapshot.exams.filter(|report| {
            snapshot.context.term.is_empty() || report.term_id == snapshot.context.term
        })
    }

    /// 最近一次当前学期考试安排拉取是否成功；失败时保留旧缓存但不可信。
    pub fn exams_trusted(&self) -> bool {
        self.current_exams().is_some() && !self.exams_failed.load(Ordering::Acquire)
    }

    /// 拉取或复用缓存的考试安排（30 分钟 TTL），供首页待办与页面共用。
    pub fn refresh_exams(
        &self,
        term: Option<&str>,
        force: bool,
    ) -> std::result::Result<model::ExamReport, String> {
        let result = self.load_exams(term, force);
        if result.is_ok() {
            let _ = self.persist();
            self.publish();
        }
        result.map_err(|error| error.message)
    }

    fn load_exams(&self, term: Option<&str>, force: bool) -> Result<model::ExamReport> {
        let requested = term
            .map(str::trim)
            .filter(|term| !term.is_empty())
            .map(str::to_string);
        let _guard = self.exams_operation.lock().unwrap();
        let profile = self.identity()?;
        let context_term = self.snapshot().context.term;
        let age = |report: &model::ExamReport| now_ms().saturating_sub(report.updated_at);

        if let Some(term) = requested.as_deref() {
            if !force {
                let cached = self
                    .snapshot()
                    .exams
                    .filter(|report| report.term_id == term);
                if let Some(report) = cached.filter(|report| age(report) < EXAMS_CACHE_TTL_MS) {
                    return Ok(report);
                }
            }
            let report =
                exams::Exams::from_app(&self.app)?.load(&profile.student_id, Some(term))?;
            let is_current = context_term.is_empty() || context_term == report.term_id;
            {
                let mut state = self.state.lock().unwrap();
                if is_current {
                    *self.current_exams.lock().unwrap() = Some(report.clone());
                    self.exams_failed.store(false, Ordering::Release);
                    state.exams = Some(report.clone());
                } else if state
                    .exams
                    .as_ref()
                    .is_none_or(|current| current.term_id == term)
                {
                    state.exams = Some(report.clone());
                }
            }
            return Ok(report);
        }

        if !force {
            if let Some(report) = self.current_exams() {
                let matches_context = context_term.is_empty() || context_term == report.term_id;
                if matches_context && age(&report) < EXAMS_CACHE_TTL_MS {
                    return Ok(report);
                }
            }
        }
        let preferred = (!context_term.is_empty()).then_some(context_term.as_str());
        let report = match exams::Exams::from_app(&self.app)?.load(&profile.student_id, preferred) {
            Ok(report) => {
                self.exams_failed.store(false, Ordering::Release);
                report
            }
            Err(error) => {
                self.exams_failed.store(true, Ordering::Release);
                return Err(error);
            }
        };
        *self.current_exams.lock().unwrap() = Some(report.clone());
        let should_sync = self
            .snapshot()
            .exams
            .as_ref()
            .is_none_or(|current| current.term_id == report.term_id);
        if should_sync {
            self.state.lock().unwrap().exams = Some(report.clone());
        }
        Ok(report)
    }

    /// 拉取上课期间的学期固定课表（eHall `wdkb/xskcb`）。
    ///
    /// 只读网络、不修改选课状态；eHall 会话未认证时返回可展示的错误提示。
    pub fn fetch_semester_schedule(
        &self,
        preferred_term: Option<&str>,
    ) -> std::result::Result<SemesterSchedule, String> {
        self.academic_client()
            .and_then(|academic| academic.semester_schedule(preferred_term))
            .map_err(|error| error.message)
    }

    /// eHall 客户端：统一走 authserver SSO 自动过 CAS（与 lms/jxxk/qw 同一套）。
    fn academic_client(&self) -> Result<academic::Academic> {
        academic::Academic::from_app(&self.app)
    }
    fn cache_snapshot(&self) -> Result<Snapshot> {
        let profile = self
            .credentials
            .load_profile()
            .map_err(Error::from)?
            .ok_or_else(|| Error::new(Failure::Session, "请先在应用中选择账户"))?;
        let live = self.snapshot();
        if live.context.student == profile.student_id {
            return Ok(live);
        }
        let mut cached: Snapshot = self
            .cache
            .lock()
            .unwrap()
            .get(&profile.student_id, "workspace", "latest")
            .map_err(Error::from)?
            .unwrap_or_default();
        cached.context.student = profile.student_id;
        cached.running = false;
        cached.logged_in = false;
        cached.authentication = Authentication::Unknown;
        cached.admission = Admission::Unchecked;
        Ok(cached)
    }
    fn login(&self) -> Result<()> {
        let profile = self.identity()?;
        if matches!(
            self.reuse_peer_session(&profile.student_id)?,
            peers::PeerReuse::Reused
        ) {
            return Ok(());
        }
        let existing = self.client(false)?;
        if !existing.token.is_empty() {
            match existing.batch_info(&profile.student_id) {
                Ok((context, info)) => {
                    return self.apply_context(&existing, &profile.student_id, context, info);
                }
                Err(e) if e.kind == Failure::Session => {}
                Err(e) if e.kind == Failure::AdmissionRestricted => {
                    self.record_admission_error(&e)?;
                    return Ok(());
                }
                Err(e) => return Err(e),
            }
        }
        let Some(_login) = self.prepare_new_login(&profile.student_id)? else {
            return Ok(());
        };
        if self.snapshot().mode == Mode::Webvpn
            && !session::gateway_valid(&self.secrets.lock().unwrap().vpn)?
        {
            return Err(Error::new(Failure::Needs2fa, "需2FA验证"));
        }
        for attempt in 1..=LOGIN_CAPTCHA_ATTEMPTS {
            self.message(if attempt == 1 {
                "正在识别验证码并登录"
            } else {
                "验证码识别未成功，正在更换验证码重试"
            });
            let mut c = self.client(true)?;
            let (token, bytes) = c.captcha()?;
            let points = match captcha::recognize(&bytes) {
                Ok(points) => points,
                Err(error) => {
                    if error == captcha::RecognitionError::ModelMissing
                        || attempt == LOGIN_CAPTCHA_ATTEMPTS
                    {
                        return Err(Error::new(
                            Failure::CaptchaRequired,
                            "自动识别未成功，请手动点选验证码",
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(LOGIN_CAPTCHA_RETRY_DELAY_MS));
                    continue;
                }
            };
            match c.login(&profile.student_id, &profile.password, &token, &points) {
                Ok(()) => {
                    self.save_client(&c)?;
                    return self.refresh_context(&c, &profile.student_id);
                }
                Err(e)
                    if e.kind == Failure::Business
                        && ["验证码", "校验码", "verifyCode", "vcode"]
                            .iter()
                            .any(|part| e.message.contains(part)) =>
                {
                    if attempt == LOGIN_CAPTCHA_ATTEMPTS {
                        return Err(Error::new(
                            Failure::CaptchaRequired,
                            "验证码未通过，请手动点选验证码",
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(LOGIN_CAPTCHA_RETRY_DELAY_MS));
                }
                Err(e) => return Err(e),
            }
        }
        Err(Error::new(
            Failure::CaptchaRequired,
            "自动识别未成功，请手动点选验证码",
        ))
    }
    fn has_recent_admission(&self, state: &Snapshot) -> bool {
        admission_is_recent(
            state,
            *self.admission_checked_at.lock().unwrap(),
            Instant::now(),
        )
    }

    fn refresh_context(&self, c: &client::Client, student: &str) -> Result<()> {
        // Login is already saved even if the school is still initializing.
        let (active_context, active_info) = match c.batch_info(student) {
            Ok(v) => v,
            Err(e) => {
                self.record_admission_error(&e)?;
                return if matches!(e.kind, Failure::Session | Failure::Needs2fa) {
                    Err(e)
                } else {
                    Ok(())
                };
            }
        };
        self.apply_context(c, student, active_context, active_info)
    }

    fn apply_context(
        &self,
        c: &client::Client,
        student: &str,
        mut active_context: Context,
        active_info: Value,
    ) -> Result<()> {
        let active_student_campus = campus::student_campus_from_entry(&active_info);
        let old = self.snapshot();
        let manual_options = if old.manual_batch
            && old.context.student == student
            && old.context.batch != active_context.batch
        {
            Some(c.options()?)
        } else {
            None
        };
        let manual_row = manual_options.as_ref().and_then(|options| {
            options["batches"]
                .as_array()
                .and_then(|batches| manual_batch_row(&old, student, batches))
                .cloned()
        });
        let mut student_campus = campus::merge_verified(
            active_student_campus,
            (old.context.student == student)
                .then_some(old.student_campus.clone())
                .flatten(),
        );
        if let Some(options) = &manual_options {
            student_campus = campus::resolve_name(student_campus, &options["campuses"]);
        }
        let (context, stage, closed, batch_name, deadline, manual_batch) = if old.manual_batch
            && old.context.student == student
            && old.context.batch == active_context.batch
        {
            if !old.context.campus.is_empty() {
                active_context.campus = old.context.campus.clone();
            }
            (
                active_context,
                plan::stage(&active_info),
                !plan::open(&active_info),
                protocol::text(&active_info["electiveBatch"]["name"]),
                protocol::text(&active_info["electiveBatch"]["endTime"]),
                false,
            )
        } else if let Some(batch) = manual_row {
            (
                old.context.clone(),
                plan::stage_from_batch(&batch),
                true,
                protocol::field(&batch, &["name", "batchName", "typeName"]),
                protocol::field(&batch, &["endTime", "endDate"]),
                true,
            )
        } else {
            if old.context.batch == active_context.batch && !old.context.campus.is_empty() {
                active_context.campus = old.context.campus.clone();
            }
            (
                active_context,
                plan::stage(&active_info),
                !plan::open(&active_info),
                protocol::text(&active_info["electiveBatch"]["name"]),
                protocol::text(&active_info["electiveBatch"]["endTime"]),
                false,
            )
        };
        let changed = !old.context.batch.is_empty() && old.context != context;
        let restored = if changed {
            let scope = serde_json::to_string(&context).unwrap();
            self.cache
                .lock()
                .unwrap()
                .get::<Snapshot>(student, "workspace", &scope)
                .map_err(Error::from)?
        } else {
            None
        };
        if changed {
            self.persist()?;
            self.pause("已进入新选课批次，任务已暂停");
        }
        let mut s = self.state.lock().unwrap();
        if changed {
            let carry = s.plan.candidates(&s.selected);
            let same_term = !context.term.is_empty() && s.context.term == context.term;
            s.plan = restored
                .as_ref()
                .map(|v| v.plan.clone())
                .unwrap_or_else(|| plan::Plan {
                    carry: if same_term { carry } else { Vec::new() },
                    ..Default::default()
                });
            s.catalog_prefs = restored.as_ref().map(|v| v.catalog_prefs.clone()).unwrap_or_default();
            s.tasks = restored.map(|v| v.tasks).unwrap_or_default();
            s.running = false;
            for t in &mut s.tasks {
                t.enabled = false;
            }
            s.courses.clear();
            s.selected.clear();
            s.updated_at = None;
            s.complete = false;
        }
        if !changed && s.stage == "preselect" && stage == "direct" && s.plan.pending.is_none() {
            s.plan.carry = s.plan.candidates(&s.selected);
            s.plan.draft = None;
            s.plan.reserve.clear();
            s.running = false;
        }
        s.context = context;
        s.student_campus = student_campus;
        s.manual_batch = manual_batch;
        s.stage = stage.into();
        s.closed = closed;
        s.batch_name = batch_name;
        s.deadline = deadline;
        s.message.clear();
        s.authenticated();
        s.admission = Admission::Ready;
        s.admission_message.clear();
        drop(s);
        self.persist()?;
        *self.admission_checked_at.lock().unwrap() = Some(Instant::now());
        self.publish();
        contract::warm(c);
        Ok(())
    }
    fn reconcile(&self, c: &client::Client) -> Result<()> {
        let s = self.snapshot();
        if manual_batch_read_only(&s) {
            return Ok(());
        }
        let selected = c.selected(&s.context)?;
        // A shared official page may overwrite the school's uncorrelated process result.
        // Only inspect it when one accepted app write can own the response.
        let target = if self.official_windows.lock().unwrap().contains_key(&s.mode) {
            None
        } else {
            process_target(&s, &selected)
        };
        let process = target.and_then(|target| {
            c.process()
                .err()
                .filter(|error| {
                    matches!(
                        error.kind,
                        Failure::Full | Failure::Business | Failure::Permanent
                    )
                })
                .map(|error| (target, error))
        });
        let current_student = self.identity()?.student_id;
        if !query_scope_current(&self.snapshot(), &s.context, s.mode, &current_student) {
            return Err(Error::new(Failure::Session, "选课范围已变化，已忽略旧选课结果"));
        }
        let mut s = self.state.lock().unwrap();
        for task in &mut s.tasks {
            reconcile_membership(task, &selected);
        }
        let mut plan_rejection = None;
        if let Some((target, error)) = process {
            match target {
                ProcessTarget::Plan => {
                    if s.plan.reject_pending().is_some() {
                        plan_rejection = Some(error);
                    }
                }
                ProcessTarget::Task(id) => {
                    if let Some(task) = s.tasks.iter_mut().find(|task| task.id == id) {
                        task.rejected(
                            error.kind == Failure::Full,
                            error.kind == Failure::Permanent,
                            error.message,
                        );
                    }
                }
            }
        }
        let groups: Vec<_> = s
            .tasks
            .iter()
            .filter(|t| t.phase == Phase::Completed)
            .filter_map(|t| t.group.clone())
            .collect();
        for t in &mut s.tasks {
            if t.group.as_ref().is_some_and(|g| groups.contains(g))
                && t.phase != Phase::Completed
                && t.pending.is_none()
            {
                t.enabled = false;
                t.phase = Phase::Stopped;
                t.message = "备选组已有课程选中".into();
            }
        }
        s.plan.observe(&selected);
        s.inherit_candidates(&selected);
        for task in &mut s.tasks {
            if blocked_by_selected_course(task, &selected) {
                task.phase = Phase::Stopped;
                task.enabled = false;
                task.message = "同课程组已有选中班级".into();
            }
        }
        s.selected = selected;
        drop(s);
        self.persist()?;
        self.publish();
        if let Some(error) = plan_rejection {
            Err(error)
        } else {
            Ok(())
        }
    }
    fn tick(&self) -> Result<()> {
        if !self.snapshot().running {
            return Ok(());
        }
        let now = now_ms();
        if now < self.next_tick.load(Ordering::SeqCst) {
            return Ok(());
        }

        let Ok(_operation) = self.operation.try_lock() else {
            return Ok(());
        };
        self.next_tick.store(now + 250, Ordering::SeqCst);
        if self.restart_retry() {
            return Ok(());
        }
        let profile = match self.identity() {
            Ok(p) => p,
            Err(e) => {
                self.pause(&e.message);
                return Err(e);
            }
        };
        let c = self.client(false)?;
        if let Err(e) = self.check_admission(&c, &profile.student_id) {
            if matches!(
                e.kind,
                Failure::Session
                    | Failure::Initializing
                    | Failure::Network
                    | Failure::Forbidden
                    | Failure::Throttled
            ) && !self
                .shared_client(self.snapshot().mode)
                .ok()
                .is_some_and(|s| s.logged_out)
            {
                self.enter_restart_window("选课系统重启中，等待恢复后继续抢课");
                return Ok(());
            }
            return Err(e);
        }
        if c.token.is_empty() {
            self.pause("请先登录选课系统");
            return Ok(());
        }
        let mut s = self.snapshot();
        if !s.running {
            return Ok(());
        }
        if self.require_direct().is_err() {
            self.pause("当前批次未开放直选，任务已暂停");
            return Ok(());
        }
        if !s.tasks.iter().any(Task::active) {
            self.pause("本轮任务已结束，请查看各课程结果");
            return Ok(());
        }
        if s.context.batch.is_empty() {
            self.refresh_context(&c, &profile.student_id)?;
            return Ok(());
        }
        let now = now_ms();
        if s.tasks.iter().any(|t| t.pending.is_some()) {
            self.next_tick.store(now + 1000, Ordering::SeqCst);
            let outcome = self.reconcile(&c);
            s = self.snapshot();
            let mut expired = false;
            for t in &mut s.tasks {
                if let Some(p) = t.pending.as_ref() {
                    if pending_expired(p, now) {
                        t.enabled = false;
                        t.phase = Phase::Uncertain;
                        t.message = "选退课结果超时未确认，请核对已选列表；未重复提交".into();
                        expired = true;
                    } else {
                        t.next_at = now + 1000;
                        t.message = "等待学校确认选退课结果；未重复提交".into();
                    }
                }
            }
            self.state.lock().unwrap().tasks = s.tasks.clone();
            if expired {
                self.persist()?;
                self.publish();
                self.pause("未决选退课超时，请核对已选列表；未重复提交");
            }
            return outcome;
        }
        if self.official_windows.lock().unwrap().contains_key(&s.mode) {
            self.reconcile(&c)?;
            s = self.snapshot();
        }
        let mut candidates: Vec<_> = s
            .tasks
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                t.active() && t.next_at <= now && t.started_at.is_none_or(|at| at <= now)
            })
            .collect();
        let eligible = candidates.clone();
        candidates.retain(|(index, t)| {
            !eligible.iter().any(|(other, c)| {
                other != index
                    && (plan::competes(&c.course, &t.course)
                        || (t.group.is_some() && c.group == t.group))
                    && (c.attempts, std::cmp::Reverse(c.priority), *other)
                        < (t.attempts, std::cmp::Reverse(t.priority), *index)
            })
        });
        candidates.sort_by_key(|(_, t)| {
            (
                !matches!(
                    t.phase,
                    Phase::Restoring | Phase::Dropping | Phase::Selecting
                ),
                t.pending.is_none(),
                std::cmp::Reverse(t.priority),
                t.next_at,
            )
        });
        let Some((index, _)) = candidates.first() else {
            return Ok(());
        };
        let task_id = s.tasks[*index].id.clone();
        let current = self
            .credentials
            .load_profile()
            .map_err(Error::from)?
            .ok_or_else(|| Error::new(Failure::Session, "请先登录应用账户"))?;
        if current.student_id != profile.student_id {
            self.switch_account(&current.student_id)?;
            self.pause("账户已切换，停止选退课");
            return Ok(());
        }
        let shared = self.shared_client(s.mode)?;
        if shared.generation != c.generation {
            return Ok(());
        }
        let Some(index) = write_ready(
            &s,
            &profile.student_id,
            c.mode,
            shared.generation,
            c.generation,
            &task_id,
        ) else {
            return Ok(());
        };
        let mut task = s.tasks[index].clone();
        if matches!(task.phase, Phase::Pending | Phase::Monitoring)
            && s.selected.iter().any(|c| {
                plan::competes(c, &task.course)
                    && task.old_course.as_ref().is_none_or(|old| old.id != c.id)
            })
        {
            task.phase = Phase::Stopped;
            task.enabled = false;
            task.message = "同课程组已有选中班级".into();
            self.state.lock().unwrap().tasks[index] = task;
            self.persist()?;
            self.publish();
            return Ok(());
        }
        if task.phase == Phase::Monitoring {
            match c.capacity(&s.context, &task.course) {
                Ok(n) if n >= task.threshold as i64 => {
                    let selected = c.selected(&s.context)?;
                    if selected.iter().any(|c| c.id == task.course.id) {
                        task.phase = Phase::Completed;
                        task.enabled = false;
                        self.state.lock().unwrap().tasks[index] = task;
                        self.persist()?;
                        return Ok(());
                    }
                    if !task
                        .old_course
                        .as_ref()
                        .is_some_and(|old| selected.iter().any(|c| c.id == old.id))
                    {
                        task.enabled = false;
                        task.message = "旧课当前未选中，已暂停换课".into();
                        self.state.lock().unwrap().tasks[index] = task;
                        self.persist()?;
                        return Ok(());
                    }
                    task.phase = Phase::Dropping;
                }
                Ok(_) => {
                    self.state.lock().unwrap().tasks[index].next_at =
                        now + task.gear.interval() as i64;
                    return Ok(());
                }
                Err(e) => {
                    self.state.lock().unwrap().tasks[index].next_at = now + 10000;
                    return Err(e);
                }
            }
        }
        let dropping = task.phase == Phase::Dropping;
        let course = if matches!(task.phase, Phase::Dropping | Phase::Restoring) {
            task.old_course
                .clone()
                .ok_or_else(|| Error::new(Failure::Protocol, "换课缺少旧课信息"))?
        } else {
            task.course.clone()
        };
        if task.phase == Phase::Pending {
            task.phase = Phase::Selecting;
        }
        task.attempts = task.attempts.saturating_add(1);
        task.pending = Some(PendingWrite {
            class_id: course.id.clone(),
            dropping,
            phase: task.phase,
            sent_at: now,
            accepted: false,
        });
        task.next_at = now + task.gear.interval() as i64;
        self.state.lock().unwrap().tasks[index] = task;
        if let Err(e) = self.persist() {
            let mut s = self.state.lock().unwrap();
            s.tasks[index].pending = None;
            s.tasks[index].enabled = false;
            drop(s);
            self.pause("缓存写入失败，未发送选退课请求");
            return Err(e);
        } // durable intent before network write
        let outcome = c.submit(&s.context, &course, dropping);
        let outcome = match outcome {
            Err(e) if e.kind == Failure::Forbidden => match c.context(&profile.student_id) {
                Err(probe) if probe.kind == Failure::Session => Err(probe),
                _ => Err(Error::new(
                    Failure::Throttled,
                    "访问被拒绝但未确认会话失效，等待后重试",
                )),
            },
            other => other,
        };
        match outcome {
            Ok(_) => {
                if let Some(index) = task_index(&self.snapshot(), &task_id) {
                    if let Some(p) = self.state.lock().unwrap().tasks[index].pending.as_mut() {
                        p.accepted = true;
                    }
                }
                self.persist()?;
                self.reconcile(&c)?;
                if task_by_id(&self.snapshot(), &task_id).is_some_and(|t| {
                    matches!(t.phase, Phase::Selecting | Phase::Restoring) && t.pending.is_none()
                }) {
                    self.next_tick.store(now + 250, Ordering::SeqCst);
                }
            }
            Err(e) => {
                if matches!(
                    e.kind,
                    Failure::Business | Failure::Full | Failure::Permanent
                ) {
                    if let Ok(selected) = c.selected(&s.context) {
                        let achieved = selected.iter().any(|v| v.id == course.id) != dropping;
                        if achieved {
                            let mut state = self.state.lock().unwrap();
                            state.tasks[index].confirmed(!dropping);
                            for task in &mut state.tasks {
                                reconcile_membership(task, &selected);
                            }
                            state.selected = selected;
                            drop(state);
                            self.persist()?;
                            self.publish();
                            return Ok(());
                        }
                    }
                }
                let mut s = self.state.lock().unwrap();
                let task = &mut s.tasks[index];
                match e.kind {
                    Failure::Full | Failure::Permanent | Failure::Business => task.rejected(
                        e.kind == Failure::Full,
                        e.kind == Failure::Permanent,
                        e.message.clone(),
                    ),
                    Failure::Session | Failure::Needs2fa => {
                        task.pending = None;
                        task.failed();
                        task.message = e.message.clone();
                        task.next_at = now + 10000;
                    }
                    Failure::Initializing | Failure::Throttled => {
                        task.pending = None;
                        task.message = e.message.clone();
                        task.next_at = now + 10000;
                    }
                    _ => {
                        task.message = "请求结果不确定，先核验已选列表".into();
                        task.next_at = now + 1000;
                    }
                }
                drop(s);
                self.persist()?;
                self.publish();
                if task_by_id(&self.snapshot(), &task_id)
                    .is_some_and(|t| t.phase == Phase::Restoring && t.pending.is_none())
                {
                    self.next_tick.store(now + 250, Ordering::SeqCst);
                }
                return Err(e);
            }
        }
        self.persist()?;
        self.publish();
        if !self.snapshot().tasks.iter().any(Task::active) {
            self.pause("本轮任务已结束，请查看各课程结果");
        }
        Ok(())
    }
    fn pause(&self, message: &str) {
        self.resume_after_auth.clear();
        self.restart_armed.store(false, Ordering::SeqCst);
        self.restart_retry_at.store(0, Ordering::SeqCst);
        self.restart_started_at.store(0, Ordering::SeqCst);
        self.generation.fetch_add(1, Ordering::SeqCst);
        let mut s = self.state.lock().unwrap();
        s.running = false;
        s.message = message.into();
        drop(s);
        let _ = self.persist();
        let _ = platform::running(0, self.generation.load(Ordering::SeqCst));
        self.publish();
        let payload = szu_core::notification::NotificationPayload::new(
            szu_core::notification::NotificationCategory::Enrollment,
            "选课任务",
            message,
        )
        .route("/study/enrollment")
        .action_label("查看任务");
        szu_core::notification::notify(&self.app, payload);
    }
    fn resume_authenticated(&self) -> Result<()> {
        let student = self.snapshot().context.student;
        if !self.resume_after_auth.take_for(&student) {
            return Ok(());
        }
        if !self.snapshot().can_select() {
            self.enter_restart_window("系统初始化中，等待恢复后继续抢课");
            return Ok(());
        }
        self.state.lock().unwrap().running = true;
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        platform::running(
            self.snapshot().tasks.iter().filter(|t| t.active()).count(),
            generation,
        )
        .map_err(Error::from)?;
        self.next_tick.store(now_ms(), Ordering::SeqCst);
        Ok(())
    }
    pub fn execute(&self, action: commands::Action) -> Result<Value> {
        use commands::Action;
        match &action {
            Action::CaptchaCancel {
                flow,
                revision,
                discard,
            } => return self.cancel_captcha(flow, *revision, *discard),
            Action::CaptchaPrepare { flow, revision } => {
                return self.prepare_captcha(flow, *revision)
            }
            Action::CaptchaPoint {
                flow,
                revision,
                challenge_id,
                points,
            } => return self.captcha_point(flow, *revision, challenge_id, points),
            Action::CaptchaSubmit {
                flow,
                revision,
                challenge_id,
                points,
            } => return self.submit_captcha(flow, *revision, challenge_id, points),
            _ => {}
        }
        if matches!(&action, Action::CacheSnapshot) {
            return Ok(json!(self.cache_snapshot()?));
        }
        if let Action::Cache { query } = &action {
            let snapshot = self.cache_snapshot()?;
            return self
                .cache
                .lock()
                .unwrap()
                .catalog(&snapshot.context.student, &snapshot.context, query)
                .map_err(Error::from);
        }
        if let Action::BatchInfo { mode } | Action::OnlineUsers { mode } = &action {
            let profile = self
                .credentials
                .load_profile()
                .map_err(Error::from)?
                .ok_or_else(|| Error::new(Failure::Session, "请先登录应用账户"))?;
            let secrets = self.secrets.lock().unwrap();
            secrets.validate_cookie_snapshots().map_err(Error::from)?;
            if secrets.student != profile.student_id {
                return Err(Error::new(Failure::Session, "账户信息正在更新"));
            }
            let c = client::Client::new(&secrets, *mode, false)?;
            drop(secrets);
            if *mode == Mode::Webvpn && session::gateway_only(&c.jar)?.is_empty() {
                return Err(Error::new(Failure::Needs2fa, "需2FA验证"));
            }
            let online = matches!(&action, Action::OnlineUsers { .. });
            return c.quiet_post(
                if online {
                    "publicinfo/onlineUsers.do"
                } else {
                    "elective/batch.do"
                },
                &[],
                if online { 3 } else { 5 },
            );
        }
        let _operation = self.operation.lock().unwrap();
        let profile = self.identity()?;
        if let Action::MuteGroup { context, .. }
        | Action::SaveDraft { context, .. }
        | Action::ApplyDraft { context }
        | Action::DiscardDraft { context }
        | Action::SelectOnce { context, .. } = &action
        {
            if *context != self.snapshot().context {
                return Err(Error::new(
                    Failure::Business,
                    "账户或选课批次已变化，请重新选择",
                ));
            }
        }
        match action {
            Action::CaptchaCancel { .. }
            | Action::CaptchaPrepare { .. }
            | Action::CaptchaPoint { .. }
            | Action::CaptchaSubmit { .. } => unreachable!(),
            Action::Snapshot => {}
            Action::CacheSnapshot
            | Action::Cache { .. }
            | Action::BatchInfo { .. }
            | Action::OnlineUsers { .. } => unreachable!(),
            Action::Session => {
                let state = self.snapshot();
                if self.has_recent_admission(&state) {
                    return Ok(json!({"status":"ready","message":"","snapshot":state}));
                }
                let peer = self.reuse_peer_session(&profile.student_id)?;
                if !matches!(peer, peers::PeerReuse::Reused) {
                    let c = self.client(false)?;
                    if c.token.is_empty() {
                        let mut state = self.state.lock().unwrap();
                        state.logged_in = false;
                        state.authentication = Authentication::Unknown;
                        state.admission = Admission::Unchecked;
                        state.admission_message.clear();
                        drop(state);
                        self.publish();
                    } else {
                        let _ = self.refresh_context(&c, &profile.student_id);
                    }
                } else if self.snapshot().can_select() {
                    self.resume_authenticated()?;
                }
                let s = self.snapshot();
                let (status, message) = if !s.logged_in && matches!(peer, peers::PeerReuse::Waiting)
                {
                    ("waitingForPeer", peers::WAITING)
                } else if !s.logged_in && s.admission == Admission::Unchecked {
                    ("required", s.admission_message.as_str())
                } else {
                    let status = match s.admission {
                        Admission::Ready => "ready",
                        Admission::Restricted => "restricted",
                        Admission::Initializing => "initializing",
                        _ => "unavailable",
                    };
                    (status, s.admission_message.as_str())
                };
                return Ok(json!({"status":status,"message":message,"snapshot":s}));
            }
            Action::Options => return self.client(false)?.options(),
            Action::Context { batch, campus } => {
                let old = self.snapshot();
                if !can_switch_context(&old) {
                    return Err(Error::new(Failure::Business, "请先核验未决选退课"));
                }
                let options = self.client(false)?.options()?;
                let selected = options["batches"]
                    .as_array()
                    .and_then(|rows| rows.iter().find(|b| protocol::text(&b["code"]) == batch))
                    .ok_or_else(|| Error::new(Failure::Protocol, "批次不在学校返回的可用列表中"))?;
                if !options["campuses"]
                    .as_array()
                    .is_some_and(|rows| rows.iter().any(|c| protocol::text(&c["code"]) == campus))
                {
                    return Err(Error::new(Failure::Protocol, "校区无效"));
                }
                self.pause("批次或校区已切换，任务暂停");
                let manual_batch = old.manual_batch || batch != old.context.batch;
                let context = Context {
                    student: profile.student_id.clone(),
                    term: protocol::field(&selected, &["schoolTerm", "schoolTermCode"]),
                    batch,
                    campus,
                };
                let scope = serde_json::to_string(&context).unwrap();
                let mut next: Snapshot = self
                    .cache
                    .lock()
                    .unwrap()
                    .get(&profile.student_id, "workspace", &scope)
                    .map_err(Error::from)?
                    .unwrap_or_default();
                if old.context.term == context.term
                    && !context.term.is_empty()
                    && old.context.batch != context.batch
                    && next.plan.draft.is_none()
                    && next.plan.reserve.is_empty()
                    && next.tasks.is_empty()
                {
                    next.plan.carry = old.plan.candidates(&old.selected);
                }
                next.context = context;
                next.student_campus = campus::resolve_name(
                    campus::merge_verified(
                        (old.context.student == profile.student_id)
                            .then_some(old.student_campus.clone())
                            .flatten(),
                        next.student_campus,
                    ),
                    &options["campuses"],
                );
                next.manual_batch = manual_batch;
                next.mode = old.mode;
                next.logged_in = old.logged_in;
                next.authentication = old.authentication;
                next.admission = Admission::Unchecked;
                next.running = false;
                next.academic = old.academic;
                next.grades = old.grades;
                next.exams = old.exams;
                *self.state.lock().unwrap() = next;
            }
            Action::Labs { course } => {
                return Ok(json!(self
                    .client(false)?
                    .labs(&self.snapshot().context, &course)?))
            }
            Action::Login => {
                if let Err(e) = self.login() {
                    if matches!(
                        e.kind,
                        Failure::Session
                            | Failure::Initializing
                            | Failure::Network
                            | Failure::Forbidden
                            | Failure::Throttled
                    ) && self.resume_after_auth.is_for(&profile.student_id)
                    {
                        self.enter_restart_window("系统初始化中，等待恢复后继续抢课");
                    }
                    return Err(e);
                }
                self.resume_authenticated()?;
            }
            Action::Captcha => {
                use base64::Engine;
                let c = self.client(true)?;
                let (token, bytes) = c.captcha()?;
                *self.challenge.lock().unwrap() = Some((c, token));
                return Ok(
                    json!({"image":format!("data:image/jpeg;base64,{}",base64::engine::general_purpose::STANDARD.encode(bytes))}),
                );
            }
            Action::Solve { points } => {
                let Some(_login) = self.prepare_new_login(&profile.student_id)? else {
                    self.resume_authenticated()?;
                    return Ok(json!(self.snapshot()));
                };
                let (mut c, token) = self
                    .challenge
                    .lock()
                    .unwrap()
                    .take()
                    .ok_or_else(|| Error::new(Failure::Protocol, "请先刷新验证码"))?;
                if !self.valid_captcha_client(&c) {
                    return Err(Error::new(
                        Failure::Session,
                        "验证码会话已更新，请重新获取验证码",
                    ));
                }
                c.login(&profile.student_id, &profile.password, &token, &points)?;
                self.save_client(&c)?;
                self.refresh_context(&c, &profile.student_id)?;
                self.resume_authenticated()?;
            }
            Action::Mode { mode } => {
                if peers::has_unsettled_writes(&self.snapshot()) {
                    self.reconcile(&self.client(false)?)?;
                    if peers::has_unsettled_writes(&self.snapshot()) {
                        return Err(Error::new(
                            Failure::Business,
                            "存在未确认选退课，暂不能切换模式",
                        ));
                    }
                }
                self.pause("访问模式已切换，请验证选课登录");
                self.state.lock().unwrap().mode = mode;
                {
                    let mut s = self.state.lock().unwrap();
                    s.logged_in = false;
                    s.authentication = Authentication::Unknown;
                    s.admission = Admission::Unchecked;
                    s.admission_message.clear();
                }
                *self.challenge.lock().unwrap() = None;
            }
            Action::Probe => {
                let vpn = self.secrets.lock().unwrap().vpn.clone();
                let probes = std::thread::scope(|scope| {
                    let a = scope.spawn(|| probe(Mode::Campus, ""));
                    let b = scope.spawn(|| probe(Mode::Webvpn, &vpn));
                    vec![a.join().unwrap(), b.join().unwrap()]
                });
                return Ok(json!(probes));
            }
            Action::Live { .. } => return Ok(Value::Null),
            Action::Refresh { query } => {
                let c = self.client(false)?;
                self.refresh_live(&c, &profile.student_id, query, false)?;
            }
            Action::Selected => {
                self.read_with_peer_session(&profile.student_id, |client| {
                    self.check_admission(client, &profile.student_id)?;
                    self.reconcile(client)
                })?;
            }
            Action::SaveDraft {
                choices, reserve, ..
            } => {
                self.require_writable_batch()?;
                self.save_draft(choices, reserve)?;
            }
            Action::DiscardDraft { .. } => {
                ensure_batch_writable(&self.snapshot())?;
                let mut state = self.state.lock().unwrap();
                if state.plan.pending.is_some() {
                    return Err(Error::new(Failure::Business, "先核验上次选退结果"));
                }
                state.plan.draft = None;
            }
            Action::ApplyDraft { .. } => {
                self.require_writable_batch()?;
                self.apply_draft(&self.client(false)?)?;
            }
            Action::VolunteerRanks { course } => {
                self.require_admission()?;
                return Ok(json!(self
                    .client(false)?
                    .ranks(&self.snapshot().context, &course)?));
            }
            Action::SelectOnce {
                course, old_course, ..
            } => {
                self.require_writable_batch()?;
                self.select_once(&self.client(false)?, course, old_course)?;
            }
            Action::MuteGroup { id, muted, .. } => {
                let state = self.snapshot();
                ensure_batch_writable(&state)?;
                let prefs = state.catalog_prefs.toggle(&state.courses, &id, muted)?;
                self.save_preferences(prefs)?;
                return Ok(json!(self.snapshot()));
            }
            Action::Pin { id, pinned } => {
                let mut s = self.state.lock().unwrap();
                s.pins.retain(|v| v != &id);
                if pinned {
                    s.pins.push(id);
                }
            }
            Action::Add { mut input } => {
                self.require_admission()?;
                self.require_direct()?;
                input.course.rank = None;
                if let Some(old) = &mut input.old_course {
                    old.rank = None;
                }
                if input.one_shot && input.old_course.is_some() {
                    return Err(Error::new(Failure::Protocol, "立即选课不能包含自动换课"));
                }
                if input.one_shot {
                    self.reconcile(&self.client(false)?)?;
                }

                if input.course.id.is_empty() || input.threshold == 0 || input.threshold > 10000 {
                    return Err(Error::new(Failure::Protocol, "任务参数无效"));
                }
                if input.old_course.is_some() && input.group.as_ref().is_some_and(|g| !g.is_empty())
                {
                    return Err(Error::new(
                        Failure::Protocol,
                        "自动换课任务不能加入普通备选组",
                    ));
                }
                if input.old_course.is_some() && !input.risk_confirmed {
                    return Err(Error::new(Failure::Permanent, "请确认自动换课退旧风险"));
                }
                if input
                    .old_course
                    .as_ref()
                    .is_some_and(|c| c.id == input.course.id)
                {
                    return Err(Error::new(Failure::Protocol, "新旧教学班不能相同"));
                }
                let mut s = self.state.lock().unwrap();
                if s.context.batch.is_empty() {
                    return Err(Error::new(Failure::Session, "请先登录并获取选课批次"));
                }
                if s.selected.iter().any(|c| c.id == input.course.id) {
                    s.message = "该教学班已经选上".into();
                    drop(s);
                    self.persist()?;
                    self.publish();
                    return Ok(json!(self.snapshot()));
                }
                if s.tasks
                    .iter()
                    .any(|t| t.active() && t.course.id == input.course.id)
                {
                    return Err(Error::new(Failure::Business, "该课程已有待抢任务"));
                }
                if input.one_shot && !s.running {
                    for t in &mut s.tasks {
                        t.enabled = false;
                    }
                }
                s.tasks.push(Task {
                    id: uuid::Uuid::new_v4().to_string(),
                    phase: if input.old_course.is_some() {
                        Phase::Monitoring
                    } else {
                        Phase::Pending
                    },
                    course: input.course,
                    old_course: input.old_course,
                    threshold: input.threshold,
                    group: input.group.filter(|g| !g.is_empty()),
                    priority: input.priority,
                    gear: input.gear,
                    failures: 0,
                    attempts: 0,
                    message: String::new(),
                    next_at: 0,
                    started_at: input.start_at,
                    enabled: true,
                    pending: None,
                    one_shot: input.one_shot,
                    goal_observed: false,
                });
                if input.one_shot {
                    s.running = true;
                    let count = s.tasks.iter().filter(|t| t.active()).count();
                    drop(s);
                    let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
                    if let Err(e) = platform::running(count, generation) {
                        self.pause(&e);
                        return Err(Error::from(e));
                    }
                }
            }
            Action::Control {
                id,
                action,
                gear,
                priority,
            } => {
                if action == "remove" {
                    let id =
                        id.ok_or_else(|| Error::new(Failure::Protocol, "请选择要移除的任务"))?;
                    let mut s = self.state.lock().unwrap();
                    if s.tasks.iter().any(|t| {
                        t.id == id
                            && (t.pending.is_some()
                                || (t.old_course.is_some()
                                    && matches!(
                                        t.phase,
                                        Phase::Dropping | Phase::Selecting | Phase::Restoring
                                    )))
                    }) {
                        return Err(Error::new(
                            Failure::Business,
                            "请先核验或停止正在换课的任务",
                        ));
                    }
                    s.tasks.retain(|t| t.id != id);
                } else if action == "pause" {
                    self.pause("任务已暂停");
                } else if action == "start" {
                    self.read_with_peer_session(&profile.student_id, |client| {
                        self.refresh_context(client, &profile.student_id)?;
                        self.require_admission()?;
                        self.require_direct()?;
                        self.reconcile(client)
                    })?;
                    let mut s = self.state.lock().unwrap();
                    if s.tasks.iter().any(|t| t.pending.is_some()) {
                        return Err(Error::new(
                            Failure::Business,
                            "请先核实未决操作，不会自动重新提交",
                        ));
                    }
                    for t in &mut s.tasks {
                        if id.as_ref().is_none_or(|id| id == &t.id)
                            && !matches!(t.phase, Phase::Completed | Phase::Stopped)
                        {
                            t.enabled = true;
                        }
                    }
                    s.running = true;
                    let count = s.tasks.iter().filter(|t| t.active()).count();
                    drop(s);
                    let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
                    if let Err(e) = platform::running(count, generation) {
                        self.pause(&e);
                        return Err(Error::from(e));
                    }
                } else {
                    let mut s = self.state.lock().unwrap();
                    for t in &mut s.tasks {
                        if id.as_ref().is_none_or(|id| id == &t.id) {
                            if action == "stop" {
                                t.enabled = false;
                                if t.pending.is_none() {
                                    t.phase = Phase::Stopped;
                                }
                            }
                            if let Some(gear) = gear {
                                t.switch_gear(gear);
                            }
                            if let Some(priority) = priority {
                                t.priority = priority;
                            }
                        }
                    }
                }
            }
            Action::Drop { course, confirmed } => {
                self.require_admission()?;
                self.require_direct()?;
                if !confirmed {
                    return Err(Error::new(Failure::Permanent, "请确认退课"));
                }
                if self.snapshot().tasks.iter().any(|t| t.pending.is_some()) {
                    return Err(Error::new(Failure::Business, "请先核验未决选退课"));
                }
                let context = self.snapshot().context;
                let c = self.client(false)?;
                let (current, info) = c.batch_info(&context.student)?;
                if current.batch != context.batch
                    || !plan::open(&info)
                    || plan::stage(&info) != "direct"
                {
                    return Err(Error::new(
                        Failure::Business,
                        "直选批次已变化，请刷新后再退课",
                    ));
                }
                if !c
                    .selected(&context)?
                    .iter()
                    .any(|selected| selected.id == course.id)
                {
                    self.state.lock().unwrap().message = "该教学班已退课，无需重复提交".into();
                    self.reconcile(&c)?;
                    return Ok(json!(self.snapshot()));
                }
                self.pause("正在退课");
                let task = Task {
                    id: uuid::Uuid::new_v4().to_string(),
                    course: course.clone(),
                    old_course: None,
                    threshold: 2,
                    group: None,
                    priority: 0,
                    gear: Gear::Medium,
                    failures: 0,
                    attempts: 0,
                    phase: Phase::Selecting,
                    message: "手动退课待核验".into(),
                    next_at: 0,
                    started_at: None,
                    enabled: true,
                    pending: Some(PendingWrite {
                        class_id: course.id.clone(),
                        dropping: true,
                        phase: Phase::Selecting,
                        sent_at: chrono::Utc::now().timestamp_millis(),
                        accepted: false,
                    }),
                    one_shot: true,
                    goal_observed: false,
                };
                {
                    let mut s = self.state.lock().unwrap();
                    for t in &mut s.tasks {
                        t.enabled = false;
                    }
                    s.tasks.push(task);
                    s.running = true;
                }
                self.persist()?;
                let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
                if let Err(e) = platform::running(1, generation) {
                    if let Some(t) = self.state.lock().unwrap().tasks.last_mut() {
                        t.pending = None;
                        t.enabled = false;
                    }
                    self.pause(&e);
                    return Err(Error::from(e));
                }
                match c.submit(&context, &course, true) {
                    Ok(_) => {
                        if let Some(p) = self
                            .state
                            .lock()
                            .unwrap()
                            .tasks
                            .last_mut()
                            .and_then(|t| t.pending.as_mut())
                        {
                            p.accepted = true;
                        }
                    }
                    Err(e) => {
                        if matches!(
                            e.kind,
                            Failure::Business
                                | Failure::Full
                                | Failure::Permanent
                                | Failure::Session
                                | Failure::Forbidden
                                | Failure::Needs2fa
                        ) {
                            let mut s = self.state.lock().unwrap();
                            let t = s.tasks.last_mut().unwrap();
                            t.pending = None;
                            t.enabled = false;
                            t.phase = Phase::Stopped;
                            t.message = e.message.clone();
                        }
                        self.persist()?;
                        return Err(e);
                    }
                }
                self.persist()?;
                self.reconcile(&c)?;
            }
            Action::Academic { recalculate } => {
                let c = self.academic_client()?;
                if recalculate {
                    let now = now_ms();
                    if self
                        .snapshot()
                        .academic_recalculation
                        .is_some_and(|at| !academic_recalculation_stale(at, now))
                    {
                        return Ok(json!({"calculating":true}));
                    }
                    self.set_recalculation(Some(now))?;
                    if let Err(e) = c.recalculate(&profile.student_id) {
                        self.set_recalculation(None)?;
                        return Err(e);
                    }
                    return Ok(json!({"calculating":true}));
                }
                let value = c.load(&profile.student_id)?;
                self.state.lock().unwrap().academic = Some(value);
            }
            Action::Grades => {
                let report = grades::Grades::from_app(&self.app)?.load()?;
                self.state.lock().unwrap().grades = Some(report);
            }
            Action::Exams { term, refresh } => {
                self.load_exams(term.as_deref(), refresh)?;
            }
            Action::OpenCalendar { ids } => {
                let report = self.snapshot().exams.ok_or_else(|| {
                    Error::new(Failure::Business, "请先加载考试安排后再添加到日历")
                })?;
                let (count, path) = calendar::export_and_open(&self.app, &report, ids.as_deref())?;
                return Ok(json!({
                    "count": count,
                    "term": report.term_id,
                    "path": path.to_string_lossy(),
                }));
            }
            Action::AcademicProgress => {
                let value = self.academic_client()?.progress(&profile.student_id)?;
                if let Some(row) = value["datas"]["byscjd"]["rows"]
                    .as_array()
                    .and_then(|r| r.first())
                {
                    let total = protocol::text(&row["ZS"]).parse::<u64>().unwrap_or(0);
                    let done = protocol::text(&row["YWCS"]).parse::<u64>().unwrap_or(0);
                    if total > 0 && done >= total {
                        self.set_recalculation(None)?;
                        self.publish();
                    }
                }
                return Ok(value);
            }
        }
        if self.snapshot().running && !self.snapshot().tasks.iter().any(Task::active) {
            self.pause("任务已停止");
        }
        self.persist()?;
        self.publish();
        Ok(json!(self.snapshot()))
    }
}
fn probe(mode: Mode, vpn: &str) -> Probe {
    let start = std::time::Instant::now();
    let result = if mode == Mode::Webvpn {
        session::gateway_valid(vpn)
    } else {
        session::client(session::jar("").unwrap()).and_then(|c| {
            c.get(format!(
                "{}/xsxkapp/sys/xsxkapp/*default/index.do",
                mode.origin()
            ))
            .timeout(Duration::from_secs(5))
            .send()
            .map(|r| r.status().is_success())
            .map_err(|_| Error::new(Failure::Network, "连接超时"))
        })
    };
    match result {
        Ok(true) => Probe {
            mode,
            latency: Some(start.elapsed().as_millis() as u64),
            ..Default::default()
        },
        Ok(false) => Probe {
            mode,
            needs_2fa: mode == Mode::Webvpn,
            message: if mode == Mode::Webvpn {
                "需2FA验证"
            } else {
                "暂不可用"
            }
            .into(),
            ..Default::default()
        },
        Err(e) => Probe {
            mode,
            needs_2fa: mode == Mode::Webvpn && e.kind == Failure::Needs2fa,
            message: e.message,
            ..Default::default()
        },
    }
}
