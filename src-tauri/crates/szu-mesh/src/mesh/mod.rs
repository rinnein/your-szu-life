//! 设备自组网与设置同步的骨架。
//!
//! 进程内有两种 EasyTier 实例：
//!
//! 1. 常驻公共中继（[`public_node`]）：应用启动即拉起，不随同步/校园网开关停止，
//!    是本机唯一的入站节点，也是功能实例之间、设备之间的中转；
//! 2. 按需功能实例（主自组网）：同步或校园网访问任一开启时运行，零监听端口，
//!    经 `ring://` 连本机公共中继。
//!
//! 功能实例运行中意味着：
//!
//! 1. 进程内有一个 `no_tun` 的 EasyTier 节点；
//! 2. 本机回环上有一个只接受 mesh token 的 HTTP 接口；
//! 3. 虚拟网端口通过 [`bridge`] 接到该接口；
//! 4. [`devices`] 按活动档位刷新设备列表。
//!
//! 网络身份由 [`identity`] 从账户资料派生；开关保存在本地 `settings.sqlite`
//! （`sync.enabled` / `sync.campus_access`），不进入同步数据。

use std::collections::{HashMap, HashSet};
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, OnceLock};

use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};

pub mod api;
pub mod bridge;
pub mod campus;
mod campus_proxy;
pub mod commands;
pub mod devices;
mod derp;
mod discovery;
pub mod identity;
mod management_rpc;
pub mod node;
pub mod pair_login;
pub mod public_node;
pub mod share_room;

/// 虚拟网内的同步接口端口（只在 overlay 命名空间里使用，不占本机端口）。
pub const SYNC_API_PORT: u16 = 54301;
/// 虚拟网内的校园网出口代理端口。
pub const CAMPUS_PROXY_PORT: u16 = 54302;

pub const STATUS_EVENT: &str = "mesh-status-changed";
pub const DEVICES_EVENT: &str = "mesh-devices-changed";

pub const DEFAULT_DEVICE_NAME: &str = "我的设备";
const MAX_DEVICE_NAME_CHARS: usize = 40;
/// 系统完全拿不到可用名称时的回退词表；按设备 ID 确定性选词。
const FALLBACK_NAMES: &[&str] = &[
    "acorn", "amber", "aspen", "bamboo", "beacon", "birch", "breeze", "brook", "cedar",
    "clover", "cobalt", "comet", "coral", "cove", "crystal", "dawn", "dune", "ember", "fern",
    "field", "fjord", "forest", "frost", "garden", "glade", "harbor", "hazel", "hill", "ivory",
    "jade", "lake", "lark", "leaf", "light", "lotus", "maple", "meadow", "mist", "moon", "moss",
    "oak", "ocean", "olive", "orchid", "pearl", "pine", "rain", "reef", "river", "rose", "sage",
    "shell", "sky", "snow", "sparrow", "spring", "star", "stone", "storm", "sun", "thunder",
    "tide", "valley", "wave", "willow", "wind",
];

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshStatusView {
    pub enabled: bool,
    /// 「同账户校园网共享」：本机是否把校园网共享给同账号设备。
    pub campus_access: bool,
    /// 本机此刻能否直接到达校园网（区域判定或探测命中）。
    pub campus_reachable: bool,
    pub running: bool,
    pub device_id: String,
    pub device_name: String,
    pub overlay_ip: Option<String>,
    /// 当前借用的校园网出口设备名（为空表示没有使用）。
    pub campus_egress: Option<String>,
    /// 本机对等接口的 loopback 端口；只用于诊断。
    pub api_port: Option<u16>,
    pub error: Option<String>,
}

struct Running {
    node: Arc<node::Node>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    api_port: u16,
    /// 对等接口的认证 token（由网络密钥派生）。
    token: Arc<str>,
}

pub struct MeshStore {
    lifecycle: tokio::sync::Mutex<Option<Running>>,
    devices: Mutex<Vec<devices::MeshDeviceView>>,
    bridges: Mutex<HashMap<Ipv4Addr, bridge::Bridge>>,
    campus_bridge: Mutex<Option<(Ipv4Addr, bridge::Bridge)>>,
    last_error: Mutex<Option<String>>,
    device_id: Mutex<Option<String>>,
    /// 系统默认名每进程解析一次，避免 JNI/hostname 被状态刷新反复调用。
    default_name: OnceLock<String>,
}

impl MeshStore {
    pub fn new() -> Self {
        Self {
            lifecycle: tokio::sync::Mutex::new(None),
            devices: Mutex::new(Vec::new()),
            bridges: Mutex::new(HashMap::new()),
            campus_bridge: Mutex::new(None),
            last_error: Mutex::new(None),
            device_id: Mutex::new(None),
            default_name: OnceLock::new(),
        }
    }

    pub fn device_id(&self) -> Result<String, String> {
        let mut cached = self.device_id.lock().map_err(|_| "设备标识锁失败")?;
        if let Some(id) = cached.as_ref() {
            return Ok(id.clone());
        }
        let id = match szu_core::preferences::load::<String>(szu_core::preferences::SYNC_DEVICE_ID)
            .map_err(|error| format!("读取设备标识失败: {error}"))?
        {
            Some(id) if !id.trim().is_empty() => id,
            _ => {
                let id = uuid::Uuid::new_v4().to_string();
                szu_core::preferences::save(szu_core::preferences::SYNC_DEVICE_ID, &id)
                    .map_err(|error| format!("保存设备标识失败: {error}"))?;
                id
            }
        };
        *cached = Some(id.clone());
        Ok(id)
    }

    pub fn device_name(&self) -> String {
        let saved =
            szu_core::preferences::load::<String>(szu_core::preferences::SYNC_DEVICE_NAME)
                .ok()
                .flatten();
        let default = self.default_name.get_or_init(|| {
            let device_id = self.device_id().unwrap_or_else(|_| "local".to_owned());
            resolve_default_name(szu_core::device::system_name(), &device_id)
        });
        resolve_device_name(saved, default.clone())
    }

    pub fn devices(&self) -> Vec<devices::MeshDeviceView> {
        self.devices
            .lock()
            .map(|devices| devices.clone())
            .unwrap_or_default()
    }

    pub fn replace_devices(&self, next: Vec<devices::MeshDeviceView>) -> bool {
        let Ok(mut current) = self.devices.lock() else {
            return false;
        };
        if *current == next {
            return false;
        }
        *current = next;
        true
    }

    fn clear_devices(&self) {
        if let Ok(mut devices) = self.devices.lock() {
            devices.clear();
        }
        if let Ok(mut bridges) = self.bridges.lock() {
            bridges.clear();
        }
    }

    fn set_error(&self, error: Option<String>) {
        if let Ok(mut last) = self.last_error.lock() {
            *last = error;
        }
    }

    fn error(&self) -> Option<String> {
        self.last_error.lock().ok().and_then(|error| error.clone())
    }

    /// 取得（必要时创建）指向 `peer` 同步接口的本机桥接端口。
    ///
    /// 调用方必须位于 tokio 运行时内：`bridge::outbound` 会 spawn 接受循环。
    pub fn bridge_port(&self, node: &Arc<node::Node>, peer: Ipv4Addr) -> Option<u16> {
        let mut bridges = self.bridges.lock().ok()?;
        if let Some(bridge) = bridges.get(&peer) {
            return Some(bridge.local_addr.port());
        }
        let bridge = bridge::outbound(node.clone(), peer, SYNC_API_PORT).ok()?;
        let port = bridge.local_addr.port();
        bridges.insert(peer, bridge);
        Some(port)
    }

    pub fn campus_peer(&self) -> Option<Ipv4Addr> {
        self.campus_bridge
            .lock()
            .ok()
            .and_then(|bridge| bridge.as_ref().map(|(ip, _)| *ip))
    }

    /// 替换当前校园网出口桥接；传 `None` 会丢弃旧桥并关闭监听。
    pub fn set_campus_bridge(&self, next: Option<(Ipv4Addr, bridge::Bridge)>) {
        if let Ok(mut current) = self.campus_bridge.lock() {
            *current = next;
        }
    }

    fn retain_bridges(&self, keep: &HashSet<Ipv4Addr>) {
        if let Ok(mut bridges) = self.bridges.lock() {
            bridges.retain(|peer, _| keep.contains(peer));
        }
    }

    fn api_port(&self) -> Option<u16> {
        self.lifecycle
            .try_lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|running| running.api_port))
    }

    /// 当前节点（用于同步引擎发起对端请求）。未运行时为 `None`。
    pub fn node(&self) -> Option<Arc<node::Node>> {
        self.lifecycle
            .try_lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|running| running.node.clone()))
    }

    /// 对等接口的认证 token。只在节点运行时可用。
    pub fn token(&self) -> Option<Arc<str>> {
        self.lifecycle
            .try_lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|running| running.token.clone()))
    }

    pub fn running(&self) -> bool {
        self.lifecycle
            .try_lock()
            .map(|guard| guard.is_some())
            .unwrap_or(true)
    }
}

pub fn enabled() -> bool {
    szu_core::preferences::load::<bool>(szu_core::preferences::SYNC_ENABLED)
        .ok()
        .flatten()
        .unwrap_or(false)
}

/// 节点是否正在运行。供同步/校园网模块判断当前能力。
pub fn is_running(app: &AppHandle) -> bool {
    app.try_state::<Arc<MeshStore>>()
        .is_some_and(|store| store.running())
}

pub fn campus_access_enabled() -> bool {
    resolve_share_enabled(
        szu_core::preferences::load::<bool>(szu_core::preferences::SYNC_CAMPUS_ACCESS)
            .ok()
            .flatten(),
    )
}

/// 「同账户校园网共享」默认开启；用户显式关闭过就尊重保存值。
fn resolve_share_enabled(saved: Option<bool>) -> bool {
    saved.unwrap_or(true)
}

pub fn status(store: &MeshStore) -> MeshStatusView {
    let devices = store.devices();
    let overlay_ip = devices
        .iter()
        .find(|device| device.is_self)
        .and_then(|device| device.overlay_ip.clone());
    let campus_egress = store.campus_peer().map(|ip| {
        let ip = ip.to_string();
        devices
            .iter()
            .find(|device| device.overlay_ip.as_deref() == Some(ip.as_str()))
            .map(|device| device.name.clone())
            .unwrap_or(ip)
    });
    MeshStatusView {
        enabled: enabled(),
        campus_access: campus_access_enabled(),
        campus_reachable: szu_core::netproxy::campus_reachable(),
        running: store.running(),
        device_id: store.device_id().unwrap_or_default(),
        device_name: store.device_name(),
        overlay_ip,
        campus_egress,
        api_port: store.api_port(),
        error: store.error(),
    }
}

fn emit_status(app: &AppHandle, store: &MeshStore) {
    let _ = app.emit(STATUS_EVENT, status(store));
}

/// 启动时拉起常驻公共中继；主组网实例登录后常驻。
/// 失败只记录日志并写进状态，不影响应用启动。
pub fn initialize(app: &AppHandle) {
    let store = app
        .try_state::<Arc<MeshStore>>()
        .map(|state| state.inner().clone());
    let Some(store) = store else {
        return;
    };
    let _ = store.device_id();
    listen_for_profile(app.clone());
    // 公共中继与登录状态、同步/共享开关都无关：先拉起它，功能实例才有 ring 对端。
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // 调试开关若已打开，恢复只读管理 RPC（仅本机回环）。
        management_rpc::restore().await;
        if let Err(error) = public_node::ensure().await {
            log::error!("公共组网初始化节点启动失败: {error}");
        }
        // 功能实例登录后常驻：借用同账号设备的校园网出口不经过任何开关，
        // 没有它就无法发现与桥接出口设备。
        ensure_running(&app).await;
    });
}

/// 账户资料就绪后拉起功能实例；已运行或还没有资料时直接返回。
pub async fn ensure_running(app: &AppHandle) {
    let Some(store) = app
        .try_state::<Arc<MeshStore>>()
        .map(|state| state.inner().clone())
    else {
        return;
    };
    if store.running() || identity::profile_present() != Some(true) {
        return;
    }
    if let Err(error) = start(app, &store).await {
        log::warn!("设备自组网启动失败: {error}");
    }
}

/// 登录/登出后重新评估功能实例要不要在跑。
fn listen_for_profile(app: AppHandle) {
    use tauri::Listener;

    let event_app = app.clone();
    app.listen("auth-state-changed", move |_| {
        let app = event_app.clone();
        tauri::async_runtime::spawn(async move {
            let Some(store) = app
                .try_state::<Arc<MeshStore>>()
                .map(|state| state.inner().clone())
            else {
                return;
            };
            match identity::profile_present() {
                Some(true) => ensure_running(&app).await,
                // 账户资料已经不存在（例如重新初始化），继续留在旧网络里没有意义。
                Some(false) => stop(&app, &store).await,
                None => {}
            }
        });
    });
}

pub async fn start(app: &AppHandle, store: &Arc<MeshStore>) -> Result<(), String> {
    let mut guard = store.lifecycle.lock().await;
    if guard.is_some() {
        return Ok(());
    }
    store.set_error(None);
    match start_inner(app, store).await {
        Ok(running) => {
            *guard = Some(running);
            emit_status(app, store);
            if enabled() {
                // 节点启动/重新启用同步时补一次完整交换；即使定时循环还在睡眠也能立即跟上。
                szu_core::settings_sync_signal::request_full();
            }
            Ok(())
        }
        Err(error) => {
            store.set_error(Some(error.clone()));
            store.clear_devices();
            emit_status(app, store);
            Err(error)
        }
    }
}

async fn start_inner(app: &AppHandle, store: &Arc<MeshStore>) -> Result<Running, String> {
    let identity = identity::derive_current()?;
    let device_id = store.device_id()?;
    let device_name = store.device_name();
    let node = Arc::new(node::Node::start(&identity, &device_name).await?);

    let token: Arc<str> = api::derive_token(&identity.network_secret).into();
    let state = api::ApiState {
        token: token.clone(),
        app: app.clone(),
        node: node.clone(),
        device_id: device_id.into(),
        device_name: device_name.clone().into(),
    };

    let (listener, allocation) = szu_core::ports::bind_loopback(szu_core::ports::PortService::Mesh, None)
        .map_err(|error| error.to_string())?;
    let api_port = allocation.port;
    let local_addr = listener
        .local_addr()
        .map_err(|error| format!("读取设备同步接口端口失败: {error}"))?;
    let listener = tokio::net::TcpListener::from_std(listener)
        .map_err(|error| format!("设备同步接口监听失败: {error}"))?;
    let router = api::router(state);
    let mut tasks = vec![tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, router).await {
            log::warn!("设备同步接口停止: {error}");
        }
    })];

    let inbound = bridge::inbound(node.clone(), SYNC_API_PORT, local_addr)
        .await
        .inspect_err(|_| {
            for task in &tasks {
                task.abort();
            }
        })?;
    tasks.push(inbound);
    // 校园网出口代理始终随节点启动；开关关闭时请求会被直接拒绝，对端也不会选它。
    match campus_proxy::serve(node.clone()).await {
        Ok(task) => tasks.push(task),
        Err(error) => log::warn!("校园网出口代理启动失败: {error}"),
    }
    tasks.push(tokio::spawn(devices::refresh_loop(
        app.clone(),
        store.clone(),
        node.clone(),
        token.clone(),
    )));

    let device_id = store.device_id().unwrap_or_default();
    store.replace_devices(vec![devices::offline_self(
        &device_id,
        &device_name,
        &app.package_info().version.to_string(),
    )]);

    Ok(Running {
        node,
        tasks,
        api_port,
        token,
    })
}

pub async fn stop(app: &AppHandle, store: &Arc<MeshStore>) {
    let mut guard = store.lifecycle.lock().await;
    if let Some(running) = guard.take() {
        for task in running.tasks {
            task.abort();
        }
        running.node.stop().await;
    }
    store.clear_devices();
    campus::clear(store);
    store.set_error(None);
    emit_status(app, store);
}

/// 保存开关。功能实例登录后常驻，因此这里不再启停节点。
pub async fn set_switches(
    app: &AppHandle,
    store: &Arc<MeshStore>,
    sync_enabled: bool,
    campus_access: bool,
) -> Result<(), String> {
    szu_core::preferences::save(szu_core::preferences::SYNC_ENABLED, &sync_enabled)
        .map_err(|error| format!("保存同步开关失败: {error}"))?;
    szu_core::preferences::save(szu_core::preferences::SYNC_CAMPUS_ACCESS, &campus_access)
        .map_err(|error| format!("保存校园网共享开关失败: {error}"))?;
    ensure_running(app).await;
    if let Some(node) = store.node() {
        campus::refresh(store, &node);
    }
    emit_status(app, store);
    Ok(())
}

pub fn normalize_device_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err("设备名称不能为空".into());
    }
    if name.chars().count() > MAX_DEVICE_NAME_CHARS {
        return Err(format!("设备名称不能超过 {MAX_DEVICE_NAME_CHARS} 个字符"));
    }
    Ok(name.to_owned())
}

fn resolve_device_name(saved: Option<String>, default: String) -> String {
    saved
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty() && value != DEFAULT_DEVICE_NAME)
        .unwrap_or(default)
}

fn resolve_default_name(system_name: Option<String>, device_id: &str) -> String {
    let name = system_name
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .map(|value| value.chars().take(MAX_DEVICE_NAME_CHARS).collect::<String>())
        .filter(|value| !value.is_empty());
    name.unwrap_or_else(|| fallback_word(device_id).to_owned())
}

fn fallback_word(device_id: &str) -> &'static str {
    if FALLBACK_NAMES.is_empty() {
        return DEFAULT_DEVICE_NAME;
    }
    let digest = Sha256::digest(device_id.as_bytes());
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&digest[..8]);
    let index = u64::from_be_bytes(bytes) as usize % FALLBACK_NAMES.len();
    FALLBACK_NAMES[index]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sharing_is_on_by_default_and_respects_an_explicit_off() {
        assert!(resolve_share_enabled(None));
        assert!(resolve_share_enabled(Some(true)));
        assert!(!resolve_share_enabled(Some(false)));
    }

    #[test]
    fn device_name_is_trimmed_and_bounded() {
        assert_eq!(normalize_device_name("  床垫  ").unwrap(), "床垫");
        assert!(normalize_device_name("   ").is_err());
        assert!(normalize_device_name(&"名".repeat(MAX_DEVICE_NAME_CHARS + 1)).is_err());
    }

    #[test]
    fn custom_device_name_wins_and_legacy_default_is_ignored() {
        assert_eq!(
            resolve_device_name(Some("  书桌  ".into()), "hostname".into()),
            "书桌"
        );
        assert_eq!(
            resolve_device_name(Some(DEFAULT_DEVICE_NAME.into()), "hostname".into()),
            "hostname"
        );
        assert_eq!(resolve_device_name(None, "hostname".into()), "hostname");
        assert_eq!(
            resolve_device_name(Some("   ".into()), "hostname".into()),
            "hostname"
        );
    }

    #[test]
    fn default_name_uses_system_name_and_truncates() {
        assert_eq!(
            resolve_default_name(Some("my-laptop".into()), "device-a"),
            "my-laptop"
        );
        let long = "x".repeat(MAX_DEVICE_NAME_CHARS + 20);
        let resolved = resolve_default_name(Some(long), "device-a");
        assert_eq!(resolved.chars().count(), MAX_DEVICE_NAME_CHARS);
    }

    #[test]
    fn default_name_falls_back_to_a_stable_word() {
        let first = resolve_default_name(None, "device-a");
        assert!(FALLBACK_NAMES.contains(&first.as_str()));
        assert_eq!(first, resolve_default_name(None, "device-a"));
        assert_eq!(
            resolve_default_name(Some("   ".into()), "device-a"),
            first
        );
    }
}
