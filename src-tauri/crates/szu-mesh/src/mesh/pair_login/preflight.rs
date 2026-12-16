//! public-init overlay 上的配对预交换服务。
//!
//! 等待方在用户明确进入等待配对界面时短暂启动本服务：`/v1/pair/preflight`
//! 通过 `public-init` 实例的 overlay 端口 [`PAIR_PREFLIGHT_PORT`] 暴露，只接受
//! 一次角色互补的拨入请求；请求携带拨入方生成的 [`PairSecret`]。成功后立即
//! 释放监听，并按角色启动临时配对 host session 或保存 client invite，后续
//! 设备信息/6 位码/凭据仍走临时 pair-login EasyTier 实例。

use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use axum::{
    extract::{DefaultBodyLimit, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use tauri::{AppHandle, Emitter, Manager};

use super::super::bridge;
use super::super::public_node;
use super::{
    client, host, now_ms, PairHostView, PairLoginStore, PairPreflightRequest,
    PairPreflightResponse, PairPreflightStatus, PairPreflightView, PairRole, PairSecret,
    PairTarget, PAIR_PREFLIGHT_EVENT, PAIR_PREFLIGHT_PORT, PAIR_PREFLIGHT_PROTOCOL, PAIR_TTL,
};
use szu_core::ports;

const PREFLIGHT_TIMEOUT: Duration = Duration::from_secs(5);
const PREFLIGHT_BODY_LIMIT: usize = 4 * 1024;
const PREFLIGHT_STOP_DELAY: Duration = Duration::from_millis(150);

enum PreflightPhase {
    Waiting,
    Accepted,
    Expired,
}

struct PreflightShared {
    role: PairRole,
    public_init_ip: Ipv4Addr,
    expires_at_ms: i64,
    app: AppHandle,
    store: Weak<PairLoginStore>,
    phase: Mutex<PreflightPhase>,
}

impl PreflightShared {
    fn view(
        &self,
        status: PairPreflightStatus,
        peer: Option<String>,
        host_view: Option<PairHostView>,
        error: Option<String>,
    ) -> PairPreflightView {
        PairPreflightView {
            role: self.role,
            status,
            public_init_ip: self.public_init_ip.to_string(),
            deep_link: PairTarget::deep_link(self.public_init_ip),
            expires_at_ms: self.expires_at_ms,
            peer_public_init_ip: peer,
            host_view,
            error,
        }
    }

    fn waiting_view(&self) -> PairPreflightView {
        self.view(PairPreflightStatus::Waiting, None, None, None)
    }

    fn emit(&self, view: &PairPreflightView) {
        let _ = self.app.emit(PAIR_PREFLIGHT_EVENT, view);
    }

    fn accept(&self) -> Result<(), (StatusCode, &'static str)> {
        let mut phase = self
            .phase
            .lock()
            .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "state unavailable"))?;
        if now_ms() >= self.expires_at_ms {
            *phase = PreflightPhase::Expired;
            return Err((StatusCode::GONE, "expired"));
        }
        match *phase {
            PreflightPhase::Waiting => {
                *phase = PreflightPhase::Accepted;
                Ok(())
            }
            PreflightPhase::Accepted => Err((StatusCode::CONFLICT, "already accepted")),
            PreflightPhase::Expired => Err((StatusCode::GONE, "expired")),
        }
    }

    fn expire(&self) -> bool {
        let Ok(mut phase) = self.phase.lock() else {
            return false;
        };
        if matches!(*phase, PreflightPhase::Waiting) {
            *phase = PreflightPhase::Expired;
            true
        } else {
            false
        }
    }
}

pub struct PreflightSession {
    shared: Arc<PreflightShared>,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    stopped: Mutex<bool>,
}

impl PreflightSession {
    pub async fn stop(self) {
        let tasks = self.take_tasks();
        for task in &tasks {
            task.abort();
        }
        for task in tasks {
            let _ = task.await;
        }
    }

    fn take_tasks(&self) -> Vec<tokio::task::JoinHandle<()>> {
        if let Ok(mut stopped) = self.stopped.lock() {
            if *stopped {
                return Vec::new();
            }
            *stopped = true;
        }
        self.tasks
            .lock()
            .map(|mut tasks| tasks.drain(..).collect())
            .unwrap_or_default()
    }
}

impl Drop for PreflightSession {
    fn drop(&mut self) {
        for task in self.take_tasks() {
            task.abort();
        }
    }
}

pub async fn stop_current(store: &PairLoginStore) {
    let session = store.preflight.lock().await.take();
    if let Some(session) = session {
        session.stop().await;
    }
}

async fn stop_matching(store: &PairLoginStore, shared: &Arc<PreflightShared>) {
    let session = {
        let mut guard = store.preflight.lock().await;
        if guard
            .as_ref()
            .is_some_and(|session| Arc::ptr_eq(&session.shared, shared))
        {
            guard.take()
        } else {
            None
        }
    };
    if let Some(session) = session {
        session.stop().await;
    }
}

/// 进入等待配对状态：确保 public-init 已就绪并短暂监听 overlay 预交换端口。
pub async fn wait(
    store: Arc<PairLoginStore>,
    app: AppHandle,
    role: PairRole,
) -> Result<PairPreflightView, String> {
    let (public_node, public_init_ip) = public_node::ensure_ready().await?;
    stop_current(&store).await;

    let (listener, _allocation) =
        ports::bind_loopback(ports::PortService::Mesh, None).map_err(|error| error.to_string())?;
    let local_addr = listener
        .local_addr()
        .map_err(|error| format!("读取配对预交换端口失败: {error}"))?;
    let listener = tokio::net::TcpListener::from_std(listener)
        .map_err(|error| format!("配对预交换服务监听失败: {error}"))?;

    let expires_at_ms = now_ms() + PAIR_TTL.as_millis() as i64;
    let shared = Arc::new(PreflightShared {
        role,
        public_init_ip,
        expires_at_ms,
        app,
        store: Arc::downgrade(&store),
        phase: Mutex::new(PreflightPhase::Waiting),
    });

    let router = Router::new()
        .route("/v1/pair/preflight", post(handle_preflight))
        .layer(DefaultBodyLimit::max(PREFLIGHT_BODY_LIMIT))
        .with_state(shared.clone());

    let serve = tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, router).await {
            log::warn!("配对预交换服务停止: {error}");
        }
    });
    let inbound = match bridge::inbound(public_node.clone(), PAIR_PREFLIGHT_PORT, local_addr).await
    {
        Ok(task) => task,
        Err(error) => {
            serve.abort();
            return Err(error);
        }
    };
    let expiry = spawn_expiry(shared.clone());
    let view = shared.waiting_view();
    let session = PreflightSession {
        shared,
        tasks: Mutex::new(vec![serve, inbound, expiry]),
        stopped: Mutex::new(false),
    };
    *store.preflight.lock().await = Some(session);
    Ok(view)
}

/// 通过 public-init overlay 向目标发起预交换，返回生成的 PairSecret 与目标地址。
pub async fn exchange(role: PairRole, input: &str) -> Result<(PairSecret, Ipv4Addr), String> {
    let (public_node, own_ip) = public_node::ensure_ready().await?;
    let target = PairTarget::parse(input)?;
    if target.ip() == own_ip {
        return Err("不能连接本机自己的 public-init 地址".into());
    }

    let pair = PairSecret::generate();
    let bridge = bridge::outbound(public_node.clone(), target.ip(), PAIR_PREFLIGHT_PORT)?;
    let client = szu_core::netproxy::overlay_client_builder()
        .timeout(PREFLIGHT_TIMEOUT)
        .build()
        .map_err(|error| format!("创建配对预交换 HTTP 客户端失败: {error}"))?;
    let url = format!("http://{}/v1/pair/preflight", bridge.local_addr);
    let request = PairPreflightRequest {
        protocol: PAIR_PREFLIGHT_PROTOCOL,
        role,
        public_init_ip: own_ip.to_string(),
        secret: pair.secret_hex().to_owned(),
    };
    let response = client
        .post(&url)
        .json(&request)
        .send()
        .await
        .map_err(|_| {
            format!(
                "无法通过 public-init 连接到对方（{}），请确认对方正在等待配对且两台设备都已加入公共网络",
                target.ip()
            )
        })?;
    let status = response.status().as_u16();
    if !response.status().is_success() {
        return Err(match status {
            409 => "对方当前不处于等待配对状态，或双方角色不匹配".to_string(),
            410 => "对方的配对等待已过期，请让对方重新生成".to_string(),
            400 => "配对预交换请求被拒绝，请确认两端应用版本一致".to_string(),
            _ => format!("配对预交换失败（HTTP {status}）"),
        });
    }
    let response: PairPreflightResponse = response
        .json()
        .await
        .map_err(|error| format!("解析配对预交换响应失败: {error}"))?;
    if response.protocol != PAIR_PREFLIGHT_PROTOCOL
        || !response.accepted
        || response.role != role.opposite()
        || !response
            .public_init_ip
            .parse::<Ipv4Addr>()
            .is_ok_and(public_node::is_public_init_ip)
    {
        return Err("对方的配对预交换响应无效".into());
    }
    Ok((pair, target.ip()))
}

async fn handle_preflight(
    State(shared): State<Arc<PreflightShared>>,
    Json(request): Json<PairPreflightRequest>,
) -> Response {
    if request.protocol != PAIR_PREFLIGHT_PROTOCOL {
        return (StatusCode::BAD_REQUEST, "protocol mismatch").into_response();
    }
    let peer_ip = match request.public_init_ip.trim().parse::<Ipv4Addr>() {
        Ok(ip) if public_node::is_public_init_ip(ip) => ip,
        _ => return (StatusCode::BAD_REQUEST, "invalid public init ip").into_response(),
    };
    if request.role != shared.role.opposite() {
        return (StatusCode::CONFLICT, "role mismatch").into_response();
    }
    let pair = match PairSecret::from_hex(&request.secret) {
        Ok(pair) => pair,
        Err(_) => return (StatusCode::BAD_REQUEST, "invalid secret").into_response(),
    };
    if let Err((status, message)) = shared.accept() {
        return (status, message).into_response();
    }

    let response = PairPreflightResponse {
        protocol: PAIR_PREFLIGHT_PROTOCOL,
        accepted: true,
        role: shared.role,
        public_init_ip: shared.public_init_ip.to_string(),
    };
    let complete = shared.clone();
    tokio::spawn(async move {
        complete_accept(complete, peer_ip, pair).await;
    });
    Json(response).into_response()
}

async fn complete_accept(shared: Arc<PreflightShared>, peer: Ipv4Addr, pair: PairSecret) {
    let Some(store) = shared.store.upgrade() else {
        return;
    };
    let cleanup_shared = shared.clone();
    let cleanup_store = store.clone();
    tokio::spawn(async move {
        tokio::time::sleep(PREFLIGHT_STOP_DELAY).await;
        stop_matching(&cleanup_store, &cleanup_shared).await;
    });

    let peer_ip = peer.to_string();
    match shared.role {
        PairRole::Client => {
            let Ok(mut invite) = store.invite.lock() else {
                let view = shared.view(
                    PairPreflightStatus::Failed,
                    Some(peer_ip),
                    None,
                    Some("保存配对邀请失败".into()),
                );
                shared.emit(&view);
                return;
            };
            *invite = Some(client::StoredInvite::new(pair));
            drop(invite);
            let view = shared.view(PairPreflightStatus::Accepted, Some(peer_ip), None, None);
            shared.emit(&view);
        }
        PairRole::Host => {
            let Some(mesh_state) = shared
                .app
                .try_state::<Arc<super::super::MeshStore>>()
                .map(|state| state.inner().clone())
            else {
                let view = shared.view(
                    PairPreflightStatus::Failed,
                    Some(peer_ip),
                    None,
                    Some("设备状态尚未初始化".into()),
                );
                shared.emit(&view);
                return;
            };
            let device_id = match mesh_state.device_id() {
                Ok(id) => id,
                Err(error) => {
                    let view = shared.view(
                        PairPreflightStatus::Failed,
                        Some(peer_ip),
                        None,
                        Some(error),
                    );
                    shared.emit(&view);
                    return;
                }
            };
            let device_name = mesh_state.device_name();
            match host::HostSession::start(shared.app.clone(), &device_id, &device_name, pair).await
            {
                Ok(session) => {
                    let host_view = session.view();
                    *store.host.lock().await = Some(session);
                    let view = shared.view(
                        PairPreflightStatus::Accepted,
                        Some(peer_ip),
                        Some(host_view),
                        None,
                    );
                    shared.emit(&view);
                }
                Err(error) => {
                    let view = shared.view(
                        PairPreflightStatus::Failed,
                        Some(peer_ip),
                        None,
                        Some(error),
                    );
                    shared.emit(&view);
                }
            }
        }
    }
}

fn spawn_expiry(shared: Arc<PreflightShared>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let delay = (shared.expires_at_ms - now_ms()).max(0) as u64;
        tokio::time::sleep(Duration::from_millis(delay)).await;
        if shared.expire() {
            let view = shared.view(PairPreflightStatus::Expired, None, None, None);
            shared.emit(&view);
            let cleanup_shared = shared.clone();
            if let Some(store) = shared.store.upgrade() {
                tokio::spawn(async move {
                    tokio::time::sleep(PREFLIGHT_STOP_DELAY).await;
                    stop_matching(&store, &cleanup_shared).await;
                });
            }
        }
    })
}
