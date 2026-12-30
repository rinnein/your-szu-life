mod client;
pub mod commands;
mod companion;
pub mod db;
mod grade_export;
pub mod migrations;
pub mod model;
mod monitor;
mod persistence;
mod preferences;
mod protocol;
mod review;
#[cfg(test)]
mod tests;
mod work;
use szu_core::campus_network;
use szu_core::storage::SharedCredentialStore;
use szu_runtime::ocr;
use client::Client;
use model::*;
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock, Weak},
    time::Instant,
};
use tauri::{Emitter, Manager};

pub struct OjStore {
    credentials: SharedCredentialStore,
    service: OnceLock<Arc<Service>>,
}
impl OjStore {
    pub fn new(credentials: SharedCredentialStore) -> Self {
        Self {
            credentials,
            service: OnceLock::new(),
        }
    }
}
pub struct Entry {
    client: Client,
    pub epoch: u64,
    pub username: String,
    gate: tokio::sync::Mutex<()>,
    state: Mutex<Status>,
}
#[derive(Default)]
struct Status {
    session: Session,
    message: String,
    /// 登录后从 `user/profile/` 读取的平台角色；`None` 表示尚未确认。
    permission: Option<u8>,
    captcha: Option<(String, String, String)>,
    last_sync: Option<i64>,
    next_sync: i64,
    failures: u32,
    offset: i64,
    progress: BTreeMap<String, (i64, Value)>,
    judged_progress: BTreeMap<String, i64>,
}
pub struct Runtime {
    data: Data,
    secrets: BTreeMap<String, Secret>,
    pub entries: BTreeMap<String, Arc<Entry>>,
    epoch: u64,
    companion_status: CompanionStatus,
    companion_requests: BTreeMap<String, i64>,
}
pub struct Service {
    app: Option<tauri::AppHandle>,
    credentials: SharedCredentialStore,
    path: PathBuf,
    pub runtime: Mutex<Runtime>,
    pub state_subscribers: szu_core::ipc_channel::SubscriberPool<OjDeltaEvent>,
    /// 后台重验证去重（键：groups:/contests:/progress:）。
    revalidating: Mutex<HashSet<String>>,
    /// 自引用，用于派生后台任务。
    self_weak: Mutex<Weak<Service>>,
    /// 上次广播的快照签名，避免 15 秒扫描重复推送。
    last_published: Mutex<Option<String>>,
    pub deadline_subscribers: szu_core::ipc_channel::SubscriberPool<OjDeadlinesEvent>,
    last_deadlines: Mutex<Option<String>>,
    /// 首页待办触发的进度补算去重。
    deadline_progress: Mutex<HashSet<String>>,
    pub list_subscribers: szu_core::ipc_channel::SubscriberPool<OjListsEvent>,
    last_lists: Mutex<Option<String>>,
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum OjDeltaEvent {
    Initial(Box<Snapshot>),
    Snapshot(Box<Snapshot>),
}

/// 首页待办只需要的扁平截止项，避免把整份站点快照推给日历。
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OjDeadline {
    pub site_id: String,
    pub site_name: String,
    pub group_id: String,
    pub id: String,
    pub title: String,
    pub begin: i64,
    pub end: i64,
    pub now: i64,
    pub is_exam: bool,
    pub accepted: i64,
    pub total: i64,
    pub has_progress: bool,
}

/// 截止项视图。
///
/// `complete` 表示每个已配置站点都贡献了缓存视图：只有此时「列表里没有某项」
/// 才能被上层当作「该项已关闭」，用于清理待办提醒记录。
#[derive(Clone, Debug, Default)]
pub struct OjDeadlineView {
    pub rows: Vec<OjDeadline>,
    pub complete: bool,
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum OjDeadlinesEvent {
    Initial(Box<Vec<OjDeadline>>),
    Snapshot(Box<Vec<OjDeadline>>),
}

/// OJ 页面需要的班级/测验缓存。键为站点 ID 或 `site:group`。
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OjLists {
    pub groups: BTreeMap<String, Vec<Group>>,
    pub contests: BTreeMap<String, Vec<Contest>>,
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum OjListsEvent {
    Initial(Box<OjLists>),
    Snapshot(Box<OjLists>),
}
impl Service {
    fn new(
        app: Option<tauri::AppHandle>,
        credentials: SharedCredentialStore,
        path: PathBuf,
    ) -> Result<Arc<Self>, String> {
        let data = persistence::read(&path)?;
        let secrets: BTreeMap<String, Secret> = credentials
            .load_oj_accounts()?
            .map(|s| serde_json::from_str(&s).map_err(|_| "OJ 账号数据损坏"))
            .transpose()?
            .unwrap_or_default();
        let mut entries = BTreeMap::new();
        let mut epoch = chrono::Utc::now().timestamp_millis() as u64;
        for site in &data.sites {
            if let Some(s) = secrets
                .get(&site.id)
                .filter(|s| s.url == site.url && !s.username.is_empty() && !s.password.is_empty())
            {
                epoch += 1;
                entries.insert(
                    site.id.clone(),
                    Arc::new(Entry {
                        client: Client::new(&site.url, &s.cookies)?,
                        epoch,
                        username: s.username.clone(),
                        gate: tokio::sync::Mutex::new(()),
                        state: Mutex::new(Status::default()),
                    }),
                );
            }
        }
        // 进度缓存单独持久化：重启后首页待办月历仍能立即判断测验是否完成。
        let progress_rows = match persistence::read_progress(&path) {
            Ok(rows) => rows,
            Err(error) => {
                log::warn!("读取 OJ 进度缓存失败: {error}");
                Vec::new()
            }
        };
        for row in progress_rows {
            let Some(entry) = entries.get(&row.site_id) else {
                continue;
            };
            if entry.username != row.account {
                continue;
            }
            entry.state.lock().unwrap().progress.insert(
                row.contest_id,
                (
                    row.updated_at_ms,
                    json!({
                        "accepted": row.accepted,
                        "total": row.total,
                        "updatedAt": row.updated_at_ms,
                    }),
                ),
            );
        }
        Ok(Arc::new(Self {
            app,
            credentials,
            path,
            runtime: Mutex::new(Runtime {
                data,
                secrets,
                entries,
                epoch,
                companion_status: CompanionStatus::default(),
                companion_requests: BTreeMap::new(),
            }),
            state_subscribers: szu_core::ipc_channel::SubscriberPool::new(),
            revalidating: Mutex::new(HashSet::new()),
            self_weak: Mutex::new(Weak::new()),
            last_published: Mutex::new(None),
            deadline_subscribers: szu_core::ipc_channel::SubscriberPool::new(),
            last_deadlines: Mutex::new(None),
            deadline_progress: Mutex::new(HashSet::new()),
            list_subscribers: szu_core::ipc_channel::SubscriberPool::new(),
            last_lists: Mutex::new(None),
        }))
    }
    fn entry(&self, id: &str) -> Result<Arc<Entry>, String> {
        self.runtime
            .lock()
            .unwrap()
            .entries
            .get(id)
            .cloned()
            .ok_or("请先配置 OJ 账号密码".into())
    }
    fn current(&self, id: &str, entry: &Entry) -> bool {
        self.runtime
            .lock()
            .unwrap()
            .entries
            .get(id)
            .is_some_and(|e| e.epoch == entry.epoch)
            && !entry.client.cancel.is_cancelled()
    }
    fn publish(&self) {
        self.publish_deadlines();
        let snapshot = self.snapshot();
        let signature = serde_json::to_string(&snapshot).unwrap_or_default();
        {
            let mut last = self.last_published.lock().unwrap();
            if last.as_deref() == Some(signature.as_str()) {
                return;
            }
            *last = Some(signature);
        }
        self.state_subscribers.broadcast(&OjDeltaEvent::Snapshot(Box::new(snapshot.clone())));
        if let Some(app) = &self.app {
            let _ = app.emit("oj-state-changed", snapshot);
        }
    }
    pub fn deadlines(&self) -> Vec<OjDeadline> {
        self.deadlines_view().rows
    }
    pub fn deadlines_view(&self) -> OjDeadlineView {
        let now = chrono::Utc::now().timestamp_millis();
        let mut missing = Vec::new();
        let mut complete = true;
        let mut sites = 0usize;
        let rows = {
            let r = self.runtime.lock().unwrap();
            let mut rows = Vec::new();
            for site in &r.data.sites {
                let Some(entry) = r.entries.get(&site.id) else {
                    // 从未使用过的站点（例如内置但未登录的 OJ）没有缓存，也不会有待办；
                    // 但「用过又登出」的站点仍有缓存，它的视图无法确认，必须判定不完整。
                    if r.data.groups.contains_key(&site.id) {
                        complete = false;
                    }
                    continue;
                };
                sites += 1;
                let (session, offset, progress) = {
                    let state = entry.state.lock().unwrap();
                    (state.session, state.offset, state.progress.clone())
                };
                let has_cache = r.data.groups.contains_key(&site.id);
                // 会话未建立但已有本地缓存时仍展示；完全没有缓存才跳过。
                if session != Session::Ready && !has_cache {
                    complete = false;
                    continue;
                }
                let Some(groups) = r.data.groups.get(&site.id) else {
                    complete = false;
                    continue;
                };
                for group in &groups.groups {
                    let Some(contests) = r
                        .data
                        .contests
                        .get(&format!("{}:{}", site.id, group.id))
                    else {
                        complete = false;
                        continue;
                    };
                    for contest in &contests.contests {
                        let parsed = progress.get(&contest.id).and_then(|(_, value)| {
                            Some((value["accepted"].as_i64()?, value["total"].as_i64()?))
                        });
                        let (accepted, total, has_progress) = match parsed {
                            Some((accepted, total)) => (accepted, total, true),
                            None => {
                                // 未开始的测验服务端尚不可见（详情 404），也没有进度可取；
                                // 失败进度不会入缓存，跳过才能避免每轮扫描重复探测。
                                if session == Session::Ready && contest.phase(now + offset) > 0 {
                                    missing.push((
                                        site.id.clone(),
                                        contest.id.clone(),
                                        entry.username.clone(),
                                        entry.epoch,
                                    ));
                                }
                                (0, 0, false)
                            }
                        };
                        rows.push(OjDeadline {
                            site_id: site.id.clone(),
                            site_name: site.name.clone(),
                            group_id: group.id.clone(),
                            id: contest.id.clone(),
                            title: contest.title.clone(),
                            begin: contest.begin,
                            end: contest.end,
                            now: contest.now,
                            is_exam: contest.is_exam,
                            accepted,
                            total,
                            has_progress,
                        });
                    }
                }
            }
            rows
        };
        // 首页日历不再自己请求进度：缺进度时在后台补算，算完由 emit_progress 再推一次。
        self.kick_missing_progress(missing);
        OjDeadlineView {
            rows,
            complete: sites > 0 && complete,
        }
    }
    fn kick_missing_progress(&self, requests: Vec<(String, String, String, u64)>) {
        if requests.is_empty() {
            return;
        }
        let Some(service) = self.self_weak.lock().unwrap().upgrade() else {
            return;
        };
        for (site_id, contest_id, account, epoch) in requests {
            let key = format!("{site_id}:{account}:{contest_id}");
            if !self.deadline_progress.lock().unwrap().insert(key.clone()) {
                continue;
            }
            let service = service.clone();
            tauri::async_runtime::spawn(async move {
                let _ = service
                    .progress(&site_id, &contest_id, false, Some(&account), Some(epoch))
                    .await;
                service.deadline_progress.lock().unwrap().remove(&key);
            });
        }
    }
    pub fn publish_deadlines(&self) {
        if self.deadline_subscribers.is_empty() {
            return;
        }
        let rows = self.deadlines();
        let signature = serde_json::to_string(&rows).unwrap_or_default();
        {
            let mut last = self.last_deadlines.lock().unwrap();
            if last.as_deref() == Some(signature.as_str()) {
                return;
            }
            *last = Some(signature);
        }
        self.deadline_subscribers
            .broadcast(&OjDeadlinesEvent::Snapshot(Box::new(rows)));
    }
    pub fn lists(&self) -> OjLists {
        let r = self.runtime.lock().unwrap();
        OjLists {
            groups: r
                .data
                .groups
                .iter()
                .map(|(key, cache)| (key.clone(), cache.groups.clone()))
                .collect(),
            contests: r
                .data
                .contests
                .iter()
                .map(|(key, cache)| (key.clone(), cache.contests.clone()))
                .collect(),
        }
    }
    /// 档位变快时把每个站点的下次同步时间提前，避免刚打开 OJ 页仍等 1 小时。
    pub fn clamp_next_sync(&self, interval_ms: i64) {
        let deadline = chrono::Utc::now().timestamp_millis() + interval_ms;
        let r = self.runtime.lock().unwrap();
        for entry in r.entries.values() {
            let mut state = entry.state.lock().unwrap();
            if state.next_sync > deadline {
                state.next_sync = deadline;
            }
        }
    }
    pub fn publish_lists(&self) {
        if self.list_subscribers.is_empty() {
            return;
        }
        let lists = self.lists();
        let signature = serde_json::to_string(&lists).unwrap_or_default();
        {
            let mut last = self.last_lists.lock().unwrap();
            if last.as_deref() == Some(signature.as_str()) {
                return;
            }
            *last = Some(signature);
        }
        self.list_subscribers
            .broadcast(&OjListsEvent::Snapshot(Box::new(lists)));
    }
    pub fn snapshot(&self) -> Snapshot {
        let r = self.runtime.lock().unwrap();
        let mut sites: Vec<_> = r
            .data
            .sites
            .iter()
            .map(|site| {
                let entry = r.entries.get(&site.id);
                let s = entry.map(|e| e.state.lock().unwrap());
                SiteView {
                    site: site.clone(),
                    enabled: entry.is_some(),
                    username: entry.map(|e| e.username.clone()).unwrap_or_default(),
                    session_generation: entry.map(|e| e.epoch),
                    session: s.as_ref().map(|s| s.session).unwrap_or(Session::Disabled),
                    message: s.as_ref().map(|s| s.message.clone()).unwrap_or_default(),
                    last_sync: s.as_ref().and_then(|s| s.last_sync),
                    has_cache: r.data.groups.contains_key(&site.id),
                }
            })
            .collect();
        sites.sort_by_key(|s| !s.enabled);
        Snapshot {
            sites,
            notices: r.data.notices.clone(),
            companion_port: r.data.companion_port,
            desktop: !cfg!(mobile),
            companion_enabled: r.data.companion_enabled,
            companion_status: r.companion_status.clone(),
        }
    }
    fn persist(&self, r: &Runtime) -> Result<(), String> {
        persistence::write(&self.path, &r.data)
    }
    fn log_request(
        &self,
        stage: &str,
        method: &str,
        path: &str,
        status: Option<u16>,
        elapsed_ms: u64,
        message: impl Into<String>,
    ) {
        let Some(app) = &self.app else { return };
        let Some(store) = app.try_state::<campus_network::CampusNetworkStore>() else {
            return;
        };
        campus_network::diagnostics::record(
            app,
            &store,
            campus_network::model::DebugLogEntry {
                timestamp_ms: chrono::Utc::now().timestamp_millis() as u64,
                level: if status.is_some_and(|value| value >= 400) {
                    "warn"
                } else {
                    "info"
                }
                .into(),
                source: "oj".into(),
                stage: stage.into(),
                http_status: status,
                elapsed_ms: Some(elapsed_ms),
                error_kind: status.filter(|value| *value >= 400).map(|_| "http".into()),
                message: Some(format!("{method} {path}: {}", message.into())),
                ..Default::default()
            },
        );
    }
    async fn request(
        &self,
        id: &str,
        e: &Entry,
        stage: &str,
        method: reqwest::Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<&Value>,
    ) -> Result<Value, client::Error> {
        let started = Instant::now();
        let method_name = method.as_str().to_owned();
        let result = e.client.request(method, path, query, body).await;
        let (status, message) = match &result {
            Ok(_) => (Some(200), "请求成功".to_owned()),
            Err(error) => (error.status, error.message.clone()),
        };
        self.log_request(
            stage,
            &method_name,
            path,
            status,
            started.elapsed().as_millis() as u64,
            message,
        );
        let _ = id;
        result
    }
    /// 设备同步：重新读取 vault 中的账号并重建运行时 entries。
    ///
    /// 与 `save_site` 的“保存账号后”副作用对齐：移除/重建客户端、递增 epoch、
    /// 删除身份变化站点的进度缓存、取消通知并广播快照。
    fn reload_accounts_from_store(&self) -> Result<(), String> {
        let secrets: BTreeMap<String, Secret> = self
            .credentials
            .load_oj_accounts()?
            .map(|raw| serde_json::from_str(&raw).map_err(|_| "OJ 账号数据损坏".to_string()))
            .transpose()?
            .unwrap_or_default();
        let mut r = self.runtime.lock().unwrap();
        let mut changed = Vec::new();
        let mut progress_changed = Vec::new();
        let sites = r.data.sites.clone();
        for site in &sites {
            let old = r
                .secrets
                .get(&site.id)
                .filter(|s| oj_secret_usable(site, s))
                .cloned();
            let new = secrets
                .get(&site.id)
                .filter(|s| oj_secret_usable(site, s))
                .cloned();
            let has_entry = r.entries.contains_key(&site.id);
            let same = match (&old, &new) {
                (Some(old), Some(new)) => oj_secret_same(old, new) && has_entry,
                (None, None) => !has_entry,
                _ => false,
            };
            if same {
                continue;
            }
            let identity_changed = match (&old, &new) {
                (Some(old), Some(new)) => old.username != new.username || old.url != new.url,
                (None, None) => false,
                _ => true,
            };
            if let Some(entry) = r.entries.remove(&site.id) {
                entry.client.cancel.cancel();
            }
            r.epoch += 1;
            if let Some(secret) = new {
                match Client::new(&site.url, &secret.cookies) {
                    Ok(client) => {
                        let epoch = r.epoch;
                        r.entries.insert(
                            site.id.clone(),
                            Arc::new(Entry {
                                client,
                                epoch,
                                username: secret.username.clone(),
                                gate: tokio::sync::Mutex::new(()),
                                state: Mutex::new(Status::default()),
                            }),
                        );
                    }
                    Err(error) => log::warn!("重建 OJ 站点 {} 失败: {error}", site.id),
                }
            }
            if identity_changed {
                progress_changed.push(site.id.clone());
            }
            changed.push(site.id.clone());
        }
        r.secrets = secrets;
        drop(r);
        for id in progress_changed {
            if let Err(error) = persistence::delete_progress_for_site(&self.path, &id) {
                log::warn!("删除 OJ 进度缓存失败: {error}");
            }
        }
        for id in changed {
            self.cancel_notifications(&id);
        }
        self.publish();
        Ok(())
    }

    fn save_site(&self, input: SiteInput) -> Result<String, String> {
        let url = client::normalize(&input.url)?.to_string();
        let name = input.name.trim();
        let username = input.username.trim();
        if name.is_empty()
            || name.len() > 200
            || username.len() > 200
            || input.password.as_ref().is_some_and(|p| p.len() > 4096)
        {
            return Err("名称或账号格式无效".into());
        }
        let mut r = self.runtime.lock().unwrap();
        let id = input
            .id
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        if input.id.is_some() && !r.data.sites.iter().any(|s| s.id == id) {
            return Err("OJ 配置不存在".into());
        }
        if r.data.sites.iter().any(|s| s.id != id && s.url == url) {
            return Err("该 OJ 地址已经存在".into());
        }
        let old = r.data.sites.iter().find(|s| s.id == id);
        let builtin = old.is_some_and(|s| s.builtin);
        let changed = old.is_some_and(|s| s.url != url);
        let mut secrets = r.secrets.clone();
        let previous = secrets.get(&id);
        let identity_changed = changed || previous.is_some_and(|s| s.username != username);
        let password = input
            .password
            .filter(|s| !s.is_empty())
            .or_else(|| {
                previous
                    .filter(|s| s.url == url && s.username == username)
                    .map(|s| s.password.clone())
            })
            .unwrap_or_default();
        if changed && !input.clear_credentials && !username.is_empty() && password.is_empty() {
            return Err("地址已变化，请重新输入密码".into());
        }
        let secret = if !input.clear_credentials && !username.is_empty() && !password.is_empty() {
            Some(Secret {
                url: url.clone(),
                username: username.into(),
                password: password.clone(),
                cookies: String::new(),
            })
        } else {
            None
        };
        if !input.clear_credentials
            && (!username.is_empty() || !password.is_empty())
            && secret.is_none()
        {
            return Err("请同时填写账号和密码".into());
        }
        if let Some(s) = &secret {
            secrets.insert(id.clone(), s.clone());
        } else {
            secrets.remove(&id);
        }
        // 只有账号身份未变时才沿用上次确认的角色；换地址/换账号/清凭据都必须重新登录确认。
        let permission = if identity_changed || secret.is_none() {
            None
        } else {
            old.and_then(|s| s.permission)
        };
        let client = secret.as_ref().map(|_| Client::new(&url, "")).transpose()?;
        let mut data = r.data.clone();
        if changed {
            data.preferences.remove(&id);
            // 换了实例地址：旧实例的班级/测验缓存必须丢弃，避免缓存先行展示错站数据。
            data.groups.remove(&id);
            let prefix = format!("{id}:");
            data.contests.retain(|key, _| !key.starts_with(&prefix));
        }
        let site = Site {
            id: id.clone(),
            name: name.into(),
            url,
            builtin,
            reminders: input.reminders,
            permission,
        };
        if let Some(old) = data.sites.iter_mut().find(|s| s.id == id) {
            *old = site
        } else {
            data.sites.push(site)
        }
        self.credentials
            .save_oj_accounts(&serde_json::to_string(&secrets).map_err(|_| "账号序列化失败")?)?;
        persistence::write(&self.path, &data)?;
        if let Some(e) = r.entries.remove(&id) {
            e.client.cancel.cancel()
        }
        r.epoch += 1;
        if let (Some(client), Some(secret)) = (client, secret) {
            let epoch = r.epoch;
            r.entries.insert(
                id.clone(),
                Arc::new(Entry {
                    client,
                    epoch,
                    username: secret.username,
                    gate: tokio::sync::Mutex::new(()),
                    state: Mutex::new(Status::default()),
                }),
            );
        }
        r.secrets = secrets;
        r.data = data;
        drop(r);
        if identity_changed {
            if let Err(error) = persistence::delete_progress_for_site(&self.path, &id) {
                log::warn!("删除 OJ 进度缓存失败: {error}");
            }
        }
        self.cancel_notifications(&id);
        self.publish();
        szu_core::settings_sync_signal::mark_dirty(
            szu_core::settings_sync_items::OJ_ACCOUNTS,
        );
        Ok(id)
    }
    fn remove(&self, id: &str) -> Result<(), String> {
        let mut r = self.runtime.lock().unwrap();
        let site = r
            .data
            .sites
            .iter()
            .find(|s| s.id == id)
            .ok_or("OJ 不存在")?;
        if site.builtin {
            return Err("内置 OJ 请使用清除账号停用".into());
        }
        let mut secrets = r.secrets.clone();
        secrets.remove(id);
        self.credentials
            .save_oj_accounts(&serde_json::to_string(&secrets).unwrap())?;
        if let Some(e) = r.entries.remove(id) {
            e.client.cancel.cancel()
        };
        r.secrets = secrets;
        r.data.sites.retain(|s| s.id != id);
        r.data.preferences.remove(id);
        r.data.notices.retain(|n| n.site_id != id);
        r.data.groups.remove(id);
        let prefix = format!("{id}:");
        r.data.contests.retain(|key, _| !key.starts_with(&prefix));
        self.persist(&r)?;
        drop(r);
        if let Err(error) = persistence::delete_progress_for_site(&self.path, id) {
            log::warn!("删除 OJ 进度缓存失败: {error}");
        }
        self.cancel_notifications(id);
        self.publish();
        szu_core::settings_sync_signal::mark_dirty(
            szu_core::settings_sync_items::OJ_ACCOUNTS,
        );
        Ok(())
    }
    fn update_status(&self, id: &str, e: &Entry, session: Session, message: &str) {
        if !self.current(id, e) {
            return;
        }
        {
            let mut s = e.state.lock().unwrap();
            s.session = session;
            s.message = message.into();
        }
        self.publish();
    }
    /// 登录时同步平台角色。只在变化时落盘与推送，避免每次扫描重写整份状态。
    fn apply_permission(&self, id: &str, e: &Entry, profile: &Value) {
        let Some(raw) = profile["permission"].as_u64() else {
            return;
        };
        let Ok(permission) = u8::try_from(raw) else {
            return;
        };
        if permission > 3 {
            log::warn!("[oj] 忽略未知角色值 {permission}");
            return;
        }
        let mut changed_status = false;
        {
            let mut state = e.state.lock().unwrap();
            if state.permission != Some(permission) {
                state.permission = Some(permission);
                changed_status = true;
            }
        }
        let mut changed_site = false;
        let snapshot = {
            let mut r = self.runtime.lock().unwrap();
            match r.data.sites.iter_mut().find(|site| site.id == id) {
                Some(site) if site.permission != Some(permission) => {
                    site.permission = Some(permission);
                    changed_site = true;
                    Some(r.data.clone())
                }
                _ => None,
            }
        };
        if let Some(data) = snapshot {
            if let Err(error) = persistence::write(&self.path, &data) {
                log::warn!("保存 OJ 角色失败: {error}");
            }
        }
        if changed_status || changed_site {
            self.publish();
        }
    }
    /// 助教工作台的最低角色校验：0 管理员 / 1 教师 / 2 助教。
    fn review_permission(&self, id: &str) -> Result<u8, String> {
        let e = self.entry(id)?;
        let live = e.state.lock().unwrap().permission;
        let persisted = if live.is_none() {
            let r = self.runtime.lock().unwrap();
            r.data
                .sites
                .iter()
                .find(|site| site.id == id)
                .and_then(|site| site.permission)
        } else {
            None
        };
        let permission = live
            .or(persisted)
            .ok_or_else(|| "尚未确认账号角色，请先登录".to_string())?;
        if permission > 2 {
            return Err("当前账号没有助教权限".into());
        }
        Ok(permission)
    }
    fn save_cookies(&self, id: &str, e: &Entry) -> Result<(), String> {
        let cookies = e.client.cookies()?;
        let mut r = self.runtime.lock().unwrap();
        if r.entries
            .get(id)
            .is_none_or(|current| current.epoch != e.epoch)
        {
            return Err("账号已变化".into());
        }
        let mut secrets = r.secrets.clone();
        if let Some(secret) = secrets.get_mut(id) {
            secret.cookies = cookies;
        }
        self.credentials
            .save_oj_accounts(&serde_json::to_string(&secrets).unwrap())?;
        r.secrets = secrets;
        Ok(())
    }
    async fn challenge(&self, id: &str, e: &Entry) -> Result<Captcha, String> {
        let response = self
            .request(
                id,
                e,
                "login.captcha",
                reqwest::Method::POST,
                "captcha/",
                &[],
                Some(&json!({})),
            )
            .await
            .map_err(|e| e.display())?;
        let key = response["captcha_key"]
            .as_str()
            .ok_or("验证码响应不兼容")?
            .to_owned();
        let raw = response["captcha_image"].as_str().ok_or("验证码图片缺失")?;
        let image = if raw.starts_with("data:image/") {
            raw.into()
        } else {
            format!("data:image/png;base64,{raw}")
        };
        if image.len() > 2 * 1024 * 1024 {
            return Err("验证码图片过大".into());
        }
        let token = uuid::Uuid::new_v4().to_string();
        if !self.current(id, e) {
            return Err("账号已变化".into());
        }
        e.state.lock().unwrap().captcha = Some((token.clone(), key, image.clone()));
        Ok(Captcha { token, image })
    }
    async fn login(
        &self,
        id: &str,
        e: &Entry,
        manual: Option<(String, String)>,
    ) -> Result<(), String> {
        if manual.is_none() {
            self.update_status(id, e, Session::Connecting, "正在连接 OJ");
            if let Ok(profile) = self
                .request(
                    id,
                    e,
                    "login.check-session",
                    reqwest::Method::GET,
                    "user/profile/",
                    &[],
                    None,
                )
                .await
            {
                if profile["username"].as_str() == Some(&e.username) {
                    self.apply_permission(id, e, &profile);
                    self.update_status(id, e, Session::Ready, "");
                    return Ok(());
                }
            }
        }
        let secret = self
            .runtime
            .lock()
            .unwrap()
            .secrets
            .get(id)
            .cloned()
            .ok_or("账号配置不存在")?;
        let mut body = json!({"username":secret.username,"password":secret.password});
        let supplied = if let Some((token, value)) = manual {
            if value.trim().is_empty() || value.len() > 32 {
                return Err("请填写验证码".into());
            }
            let mut state = e.state.lock().unwrap();
            if state.captcha.is_none() {
                return Err("验证码已失效，请刷新".into());
            }
            let (_, key, _) = state
                .captcha
                .take_if(|(current, _, _)| *current == token)
                .ok_or("验证码已变化，请重新填写")?;
            Some((key, value))
        } else {
            let options = self
                .request(
                    id,
                    e,
                    "login.options",
                    reqwest::Method::GET,
                    "sys/options/",
                    &[],
                    None,
                )
                .await
                .map_err(|error| {
                    self.update_status(id, e, Session::NetworkError, &error.message);
                    error.display()
                })?;
            if options["enable_captcha"].as_bool().unwrap_or(true) {
                let c = self.challenge(id, e).await?;
                use base64::Engine;
                let raw = c.image.split_once(',').ok_or("验证码格式不支持")?.1;
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(raw)
                    .map_err(|_| "验证码编码无效")?;
                let task = tauri::async_runtime::spawn_blocking(move || ocr::recognize(&bytes));
                let answer_result = tokio::time::timeout(std::time::Duration::from_secs(15), task)
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or_else(|| Err("captcha_recognition_failed".into()));
                if let Err(error) = &answer_result {
                    if error == "ocr_model_missing" || error == "ocr_model_invalid" {
                        self.update_status(id, e, Session::CaptchaRequired, "请手填验证码");
                        return Err(error.clone());
                    }
                }
                let answer = answer_result
                    .ok()
                    .filter(|s| !s.is_empty() && s.len() <= 32);
                let Some(answer) = answer else {
                    self.update_status(
                        id,
                        e,
                        Session::CaptchaRequired,
                        "自动识别未完成，请手填验证码",
                    );
                    return Err("请手填验证码".into());
                };
                let key = e
                    .state
                    .lock()
                    .unwrap()
                    .captcha
                    .take()
                    .map(|(_, key, _)| key)
                    .ok_or("验证码已变化")?;
                Some((key, answer))
            } else {
                None
            }
        };
        if let Some((key, value)) = supplied {
            body["captcha_key"] = json!(key);
            body["captcha_value"] = json!(value)
        }
        if !self.current(id, e) {
            return Err("账号已变化".into());
        }
        match self
            .request(
                id,
                e,
                "login.submit",
                reqwest::Method::POST,
                "user/login/",
                &[],
                Some(&body),
            )
            .await
        {
            Ok(response) if response["id"].is_number() || response["id"].is_string() => {
                let profile = self
                    .request(
                        id,
                        e,
                        "login.verify",
                        reqwest::Method::GET,
                        "user/profile/",
                        &[],
                        None,
                    )
                    .await
                    .map_err(|er| {
                        self.update_status(id, e, Session::LoginFailed, "登录身份未确认，请重试");
                        er.display()
                    })?;
                if profile["username"].as_str() != Some(e.username.as_str()) {
                    self.update_status(id, e, Session::LoginFailed, "登录身份未确认");
                    return Err("登录身份未确认".into());
                }
                self.apply_permission(id, e, &profile);
                self.save_cookies(id, e)?;
                e.state.lock().unwrap().captcha = None;
                self.update_status(id, e, Session::Ready, "");
                Ok(())
            }
            result => {
                let message = result
                    .err()
                    .map(|e| e.display())
                    .unwrap_or("登录返回异常".into());
                self.update_status(
                    id,
                    e,
                    Session::CaptchaRequired,
                    "登录未完成，请检查账号密码并重新获取验证码",
                );
                Err(message)
            }
        }
    }
    async fn ensure(&self, id: &str, e: &Entry) -> Result<(), String> {
        let status = e.state.lock().unwrap().session;
        if status == Session::Ready {
            Ok(())
        } else if matches!(status, Session::CaptchaRequired | Session::LoginFailed) {
            Err("请先处理 OJ 登录".into())
        } else {
            self.login(id, e, None).await
        }
    }
    async fn read(
        &self,
        id: &str,
        e: &Entry,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<Value, String> {
        match self
            .request(id, e, "read", reqwest::Method::GET, path, query, None)
            .await
        {
            Ok(v) => Ok(v),
            Err(error) if error.status == Some(401) => {
                self.update_status(id, e, Session::Disabled, "登录已过期");
                self.login(id, e, None).await?;
                self.request(id, e, "read.retry", reqwest::Method::GET, path, query, None)
                    .await
                    .map_err(|e| e.display())
            }
            Err(error) => Err(error.message),
        }
    }
    async fn list(
        &self,
        id: &str,
        e: &Entry,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<Vec<Value>, String> {
        let started = Instant::now();
        let result = e.client.list(path, query).await;
        self.log_request(
            "list",
            "GET",
            path,
            result
                .as_ref()
                .err()
                .and_then(|error| error.status)
                .or_else(|| result.as_ref().ok().map(|_| 200)),
            started.elapsed().as_millis() as u64,
            result
                .as_ref()
                .err()
                .map(|error| error.message.clone())
                .unwrap_or_else(|| "请求成功".into()),
        );
        match result {
            Ok(rows) => Ok(rows),
            Err(error) if error.status == Some(401) => {
                self.update_status(id, e, Session::Disabled, "登录已过期");
                self.login(id, e, None).await?;
                e.client
                    .list(path, query)
                    .await
                    .map_err(|error| error.display())
            }
            Err(error) => Err(error.display()),
        }
    }
    /// 班级列表：命中缓存立即返回（无论多旧），过期条目后台重验证。
    /// `force` 用于页面“刷新”按钮，跳过缓存并阻塞拉取。
    pub async fn groups(&self, id: &str, force: bool) -> Result<Vec<Group>, String> {
        if !force {
            if let Some((groups, updated_at)) = self.stored_groups(id) {
                self.maybe_revalidate(format!("groups:{id}"), updated_at);
                return Ok(groups);
            }
        }
        let groups = self.network_groups(id).await?;
        self.store_groups(id, &groups);
        self.emit_cache_changed(&format!("groups:{id}"));
        Ok(groups)
    }
    /// 测验列表：与班级列表同样的缓存先行语义。
    pub async fn contests(&self, id: &str, group: &str, force: bool) -> Result<Vec<Contest>, String> {
        protocol::id(&json!(group)).map_err(|e| e.message)?;
        let key = format!("{id}:{group}");
        if !force {
            if let Some((contests, updated_at)) = self.stored_contests(&key) {
                self.maybe_revalidate(format!("contests:{key}"), updated_at);
                return Ok(contests);
            }
        }
        let contests = self.network_contests(id, group).await?;
        self.store_contests(&key, &contests);
        self.emit_cache_changed(&format!("contests:{key}"));
        Ok(contests)
    }
    async fn network_groups(&self, id: &str) -> Result<Vec<Group>, String> {
        let e = self.entry(id)?;
        let _guard = e.gate.lock().await;
        self.ensure(id, &e).await?;
        self.list(id, &e, "groups/", &[])
            .await?
            .iter()
            .map(protocol::group)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.message)
    }
    async fn network_contests(&self, id: &str, group: &str) -> Result<Vec<Contest>, String> {
        protocol::id(&json!(group)).map_err(|e| e.message)?;
        let e = self.entry(id)?;
        let _guard = e.gate.lock().await;
        self.ensure(id, &e).await?;
        self.list(id, &e, "contests/", &[("group", group.into())])
            .await?
            .iter()
            .map(protocol::contest)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.message)
    }
    /// 过期条目派发后台重验证（去重，不阻塞调用方）。
    fn maybe_revalidate(&self, key: String, updated_at: i64) {
        if self.app.is_none() || !list_cache_expired(updated_at) {
            return;
        }
        if !self.revalidating.lock().unwrap().insert(key.clone()) {
            return;
        }
        let Some(this) = self.self_weak.lock().unwrap().upgrade() else {
            self.revalidating.lock().unwrap().remove(&key);
            return;
        };
        tauri::async_runtime::spawn(async move {
            let result = this.revalidate_cache_entry(&key).await;
            this.revalidating.lock().unwrap().remove(&key);
            match result {
                Ok(()) => this.emit_cache_changed(&key),
                Err(error) => log::warn!("[oj] 缓存重验证失败 {key}: {error}"),
            }
        });
    }
    async fn revalidate_cache_entry(&self, key: &str) -> Result<(), String> {
        if let Some(site) = key.strip_prefix("groups:") {
            let groups = self.network_groups(site).await?;
            self.store_groups(site, &groups);
            return Ok(());
        }
        if let Some(rest) = key.strip_prefix("contests:") {
            let (site, group) = rest.split_once(':').ok_or("缓存键无效")?;
            let contests = self.network_contests(site, group).await?;
            self.store_contests(&format!("{site}:{group}"), &contests);
            return Ok(());
        }
        if let Some(rest) = key.strip_prefix("progress:") {
            let (site, rest) = rest.split_once(':').ok_or("缓存键无效")?;
            let (account, contest) = rest.split_once(':').ok_or("缓存键无效")?;
            let e = self.entry(site)?;
            if e.username != account {
                return Ok(());
            }
            self.compute_progress(site, &e, contest).await?;
            return Ok(());
        }
        Err("缓存键无效".into())
    }
    fn emit_cache_changed(&self, key: &str) {
        if let Some(app) = &self.app {
            let _ = app.emit("oj-cache-changed", key.to_string());
        }
    }
    fn stored_groups(&self, id: &str) -> Option<(Vec<Group>, i64)> {
        let r = self.runtime.lock().unwrap();
        r.data
            .groups
            .get(id)
            .map(|cache| (cache.groups.clone(), cache.updated_at))
    }
    fn stored_contests(&self, key: &str) -> Option<(Vec<Contest>, i64)> {
        let r = self.runtime.lock().unwrap();
        r.data
            .contests
            .get(key)
            .map(|cache| (cache.contests.clone(), cache.updated_at))
    }
    fn store_groups(&self, id: &str, groups: &[Group]) {
        let snapshot = {
            let mut r = self.runtime.lock().unwrap();
            r.data.groups.insert(
                id.to_string(),
                GroupCache {
                    groups: groups.to_vec(),
                    updated_at: chrono::Utc::now().timestamp_millis(),
                },
            );
            r.data.clone()
        };
        if let Err(error) = persistence::write(&self.path, &snapshot) {
            log::warn!("保存 OJ 班级缓存失败: {error}");
        }
        self.publish_deadlines();
        self.publish_lists();
    }
    fn store_contests(&self, key: &str, contests: &[Contest]) {
        let snapshot = {
            let mut r = self.runtime.lock().unwrap();
            r.data.contests.insert(
                key.to_string(),
                ContestCache {
                    contests: contests.to_vec(),
                    updated_at: chrono::Utc::now().timestamp_millis(),
                },
            );
            r.data.clone()
        };
        if let Err(error) = persistence::write(&self.path, &snapshot) {
            log::warn!("保存 OJ 测验缓存失败: {error}");
        }
        self.publish_deadlines();
        self.publish_lists();
    }
    /// 后台扫描一次写回整个站点的班级与测验列表，避免每个分组各写一次整份状态。
    fn store_lists(&self, id: &str, groups: &[Group], contests: &[(String, Vec<Contest>)]) {
        let snapshot = {
            let mut r = self.runtime.lock().unwrap();
            let now = chrono::Utc::now().timestamp_millis();
            r.data.groups.insert(
                id.to_string(),
                GroupCache {
                    groups: groups.to_vec(),
                    updated_at: now,
                },
            );
            for (group_id, rows) in contests {
                r.data.contests.insert(
                    format!("{id}:{group_id}"),
                    ContestCache {
                        contests: rows.clone(),
                        updated_at: now,
                    },
                );
            }
            r.data.clone()
        };
        if let Err(error) = persistence::write(&self.path, &snapshot) {
            log::warn!("保存 OJ 列表缓存失败: {error}");
        }
        self.publish_deadlines();
        self.publish_lists();
    }
}

/// 班级/测验列表的本地缓存有效期。页面再次打开时先用缓存渲染，
/// 过期后才会走网络；网络失败则继续使用旧缓存。
const LIST_CACHE_TTL_MS: i64 = 10 * 60 * 1000;

fn list_cache_expired(updated_at: i64) -> bool {
    chrono::Utc::now().timestamp_millis() - updated_at > LIST_CACHE_TTL_MS
}
pub fn initialize(app: &tauri::AppHandle) -> Result<(), String> {
    let store = app.state::<OjStore>();
    let service = Service::new(
        Some(app.clone()),
        store.credentials.clone(),
        app.path()
            .app_data_dir()
            .map_err(|_| "OJ 数据目录不可用")?
            .join("oj/state.sqlite"),
    )?;
    *service.self_weak.lock().unwrap() = Arc::downgrade(&service);
    store
        .service
        .set(service.clone())
        .map_err(|_| "OJ 已初始化")?;
    service.cancel_legacy_scheduled();
    monitor::start(service);
    Ok(())
}
pub fn service(app: &tauri::AppHandle) -> Result<Arc<Service>, String> {
    app.state::<OjStore>()
        .service
        .get()
        .cloned()
        .ok_or("OJ 服务尚未初始化".into())
}

/// 设备同步：账号写入 vault 后重新加载运行时 entries。
pub fn reload_synced_accounts(app: &tauri::AppHandle) -> Result<(), String> {
    service(app)?.reload_accounts_from_store()
}

fn oj_secret_usable(site: &Site, secret: &Secret) -> bool {
    secret.url == site.url && !secret.username.is_empty() && !secret.password.is_empty()
}

fn oj_secret_same(a: &Secret, b: &Secret) -> bool {
    a.username == b.username && a.password == b.password && a.url == b.url
}

