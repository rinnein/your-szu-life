//! 调试用的 EasyTier 只读管理 RPC。
//!
//! 内置的所有实例（公共中继、主同步、配对、签到房间）共享进程唯一的
//! [`super::node::instance_manager`]，管理 RPC 也挂在同一个 manager 上，因此能列出全部实例。
//! 这里只启用上游的只读管理面（peer / connector 状态），不暴露任何实例配置或日志写入接口。
//! 仅监听本机回环，端口从 `MESH_PORT_RANGE` 分配，不走 EasyTier 默认的 0.0.0.0:15888。

use std::sync::{Mutex, OnceLock};

use easytier::proto::rpc::standalone::RuntimeRpcListener;
use easytier::rpc_service::api::ReadOnlyApiRpcServer;
use serde::Serialize;
use szu_core::ports::{self, PortService};
use tauri::Emitter;

const EVENT: &str = "mesh-management-rpc-changed";

type Server = ReadOnlyApiRpcServer<RuntimeRpcListener>;

struct State {
    server: Option<Server>,
    /// 当前绑定的回环地址；随每次启动更新。
    address: Option<String>,
    /// 最近一次启动失败的原因。
    error: Option<String>,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

fn state() -> &'static Mutex<State> {
    STATE.get_or_init(|| {
        Mutex::new(State {
            server: None,
            address: None,
            error: None,
        })
    })
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshManagementInstanceView {
    /// instance_name，用于 `easytier-cli -n <name>` 寻址（重名有歧义时改用 id）。
    pub name: String,
    /// instance_id（UUID），多实例时按它寻址。
    pub id: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshManagementRpcView {
    /// 持久化开关值，决定开关的显示状态。
    pub enabled: bool,
    /// 当前实际监听的回环地址（运行中才有）；所有实例共享这一个端口。
    pub address: Option<String>,
    /// 最近一次启动失败的原因。
    pub error: Option<String>,
    /// 当前进程内全部运行中的 EasyTier 实例（名称 + 实例 ID）。
    pub instances: Vec<MeshManagementInstanceView>,
}

pub fn enabled() -> bool {
    szu_core::preferences::load::<bool>(szu_core::preferences::MESH_MANAGEMENT_RPC_ENABLED)
        .ok()
        .flatten()
        .unwrap_or(false)
}

fn snapshot() -> MeshManagementRpcView {
    let (address, error) = state()
        .lock()
        .map(|guard| (guard.address.clone(), guard.error.clone()))
        .unwrap_or((None, None));
    let instances = super::node::instance_manager()
        .instances()
        .into_iter()
        .map(|instance| MeshManagementInstanceView {
            name: instance.instance_name().to_string(),
            id: instance.instance_id().to_string(),
        })
        .collect();
    MeshManagementRpcView {
        enabled: enabled(),
        address,
        error,
        instances,
    }
}

pub fn view() -> MeshManagementRpcView {
    snapshot()
}

/// 按当前偏好恢复管理 RPC。应用启动、preferences 已初始化后调用。
pub async fn restore() {
    if enabled() {
        if let Err(error) = start().await {
            log::error!("EasyTier 只读管理 RPC 启动失败: {error}");
        }
    }
}

/// 启动只读管理 RPC；必须传完整回环地址，否则上游会把纯数字端口解析成 0.0.0.0。
pub async fn start() -> Result<(), String> {
    let allocation = ports::reserve_loopback(PortService::Mesh, None)
        .map_err(|error| format!("分配回环端口失败: {error}"))?;
    let address = format!("127.0.0.1:{}", allocation.port);
    let server =
        ReadOnlyApiRpcServer::new(Some(address.clone()), None, super::node::instance_manager())
            .map_err(|error| format!("创建只读管理 RPC 失败: {error}"))?
            .serve()
            .await
            .map_err(|error| format!("启动只读管理 RPC 失败: {error}"))?;

    let mut guard = state()
        .lock()
        .map_err(|_| "管理 RPC 状态被占用".to_string())?;
    guard.server = Some(server);
    guard.address = Some(address.clone());
    guard.error = None;
    log::info!("EasyTier 只读管理 RPC 已启动: {address}");
    Ok(())
}

/// 停止管理 RPC：drop server 即注销所有 RPC 服务并中止任务。
pub fn stop() {
    if let Ok(mut guard) = state().lock() {
        guard.server = None;
        guard.address = None;
    }
    log::info!("EasyTier 只读管理 RPC 已停止");
}

/// 打开/关闭开关，持久化偏好并即时启停；返回最新状态供命令回显。
pub async fn set(enabled: bool) -> Result<MeshManagementRpcView, String> {
    szu_core::preferences::save(szu_core::preferences::MESH_MANAGEMENT_RPC_ENABLED, &enabled)
        .map_err(|error| format!("保存管理 RPC 开关失败: {error}"))?;

    let result = if enabled { start().await } else { Ok(()) };
    if let Err(error) = result {
        if let Ok(mut guard) = state().lock() {
            guard.error = Some(error.clone());
        }
        return Err(error);
    }
    if !enabled {
        stop();
    }
    Ok(snapshot())
}

pub fn emit(app: &tauri::AppHandle, view: &MeshManagementRpcView) {
    let _ = app.emit(EVENT, view);
}
