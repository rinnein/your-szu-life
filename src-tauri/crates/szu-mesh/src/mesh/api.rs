//! 对等设备之间唯一的 HTTP 接口。
//!
//! 服务只监听本机回环（由 [`super::bridge`] 从虚拟网转发进来），请求必须带
//! `x-mesh-token`。token 由网络密钥派生，因此只有同网络（= 同一账号）的设备能
//! 读到设备状态与同步数据。
//!
//! 响应使用固定字符串而不是 Rust 枚举，避免两端版本不一致时整份响应解析失败。

use std::sync::Arc;

use axum::{
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use tauri::Manager;

use super::node::Node;
use szu_core::preferences;
use crate::settings_sync::engine::{decode_vv, SyncStore};

pub const TOKEN_HEADER: &str = "x-mesh-token";

/// 任意两台设备之间的自我描述。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PeerStatus {
    pub device_id: String,
    pub name: String,
    pub platform: String,
    pub app_version: String,
    pub overlay_ip: Option<String>,
    /// 对端是否开启了设置同步（未开启时不会响应同步请求）。
    #[serde(default)]
    pub sync_enabled: bool,
    /// 对端是否开启了「同账户校园网共享」。
    #[serde(default)]
    pub campus_access: bool,
    /// 对端此刻能否直接到达校园网（区域判定或探测命中）。
    #[serde(default)]
    pub campus_reachable: bool,
    #[serde(default)]
    pub on_campus: bool,
    #[serde(default)]
    pub region: String,
    #[serde(default)]
    pub network_state: String,
    #[serde(default)]
    pub ssid: Option<String>,
}

#[derive(Clone)]
pub struct ApiState {
    pub token: Arc<str>,
    pub app: tauri::AppHandle,
    pub node: Arc<Node>,
    pub device_id: Arc<str>,
    pub device_name: Arc<str>,
    pub student_id: Arc<str>,
    pub network_name: Arc<str>,
    pub enrollment_key: Arc<[u8; 32]>,
}

pub fn router(state: ApiState) -> Router {
    Router::new()
        .route("/v1/status", get(status))
        .route(
            "/v1/enrollment/offer",
            post(super::enrollment_peers::offer)
                .layer(DefaultBodyLimit::max(1024 * 1024)),
        )
        .route("/v2/sync/state", get(sync_state))
        .route("/v2/sync/exchange", post(sync_exchange))
        // Loro 初始全量历史可能较大；按 64 MiB 上限接收 updates。
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
        .with_state(state)
}

fn sync_store(app: &tauri::AppHandle) -> Option<Arc<SyncStore>> {
    app.try_state::<Arc<SyncStore>>()
        .map(|store| store.inner().clone())
}

/// 同步接口只在「设置同步」开启时可用；关闭时对端会直接得到 403。
fn sync_available() -> Result<(), Response> {
    if preferences::load::<bool>(preferences::SYNC_ENABLED)
        .ok()
        .flatten()
        .unwrap_or(false)
    {
        Ok(())
    } else {
        Err((StatusCode::FORBIDDEN, "sync disabled").into_response())
    }
}

async fn sync_state(State(state): State<ApiState>, headers: HeaderMap) -> Response {
    if !authorized(&headers, &state.token) {
        return (StatusCode::UNAUTHORIZED, "invalid mesh token").into_response();
    }
    if let Err(response) = sync_available() {
        return response;
    }
    let Some(store) = sync_store(&state.app) else {
        return (StatusCode::SERVICE_UNAVAILABLE, "sync unavailable").into_response();
    };
    match store.peer_state(&state.app).await {
        Ok(value) => Json(value).into_response(),
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error).into_response(),
    }
}

async fn sync_exchange(
    State(state): State<ApiState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !authorized(&headers, &state.token) {
        return (StatusCode::UNAUTHORIZED, "invalid mesh token").into_response();
    }
    if let Err(response) = sync_available() {
        return response;
    }
    let Some(store) = sync_store(&state.app) else {
        return (StatusCode::SERVICE_UNAVAILABLE, "sync unavailable").into_response();
    };
    let Some(encoded) = headers
        .get("x-sync-vv")
        .and_then(|value| value.to_str().ok())
    else {
        return (StatusCode::BAD_REQUEST, "missing x-sync-vv").into_response();
    };
    let from = match decode_vv(encoded) {
        Ok(vv) => vv,
        Err(error) => return (StatusCode::BAD_REQUEST, error).into_response(),
    };
    match store.peer_exchange(&state.app, from, &body).await {
        Ok((updates, vv)) => {
            let mut response = Response::new(Body::from(updates));
            *response.status_mut() = StatusCode::OK;
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/octet-stream"),
            );
            if let Ok(value) = HeaderValue::from_str(&vv) {
                response.headers_mut().insert("x-sync-vv", value);
            }
            response
        }
        Err(error) => (StatusCode::BAD_REQUEST, error).into_response(),
    }
}

async fn status(State(state): State<ApiState>, headers: HeaderMap) -> Response {
    if !authorized(&headers, &state.token) {
        return (StatusCode::UNAUTHORIZED, "invalid mesh token").into_response();
    }
    match build_status(&state).await {
        Ok(status) => Json(status).into_response(),
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error).into_response(),
    }
}

async fn build_status(state: &ApiState) -> Result<PeerStatus, String> {
    local_status(&state.app, &state.node, &state.device_id, &state.device_name).await
}

/// 本机对外的自我描述。设备列表里的「本机」与 `/v1/status` 共用这一份。
pub async fn local_status(
    app: &tauri::AppHandle,
    node: &Node,
    device_id: &str,
    device_name: &str,
) -> Result<PeerStatus, String> {
    let overlay_ip = node
        .self_info()
        .await
        .and_then(|info| info.ipv4)
        .map(|ip| ip.to_string());
    let (on_campus, region, network_state, ssid) = campus_status(app);
    Ok(PeerStatus {
        device_id: device_id.to_owned(),
        name: device_name.to_owned(),
        platform: std::env::consts::OS.to_string(),
        app_version: app.package_info().version.to_string(),
        overlay_ip,
        sync_enabled: preferences::load::<bool>(preferences::SYNC_ENABLED)
            .ok()
            .flatten()
            .unwrap_or(false),
        campus_access: super::campus_access_enabled(),
        campus_reachable: szu_core::netproxy::campus_reachable(),
        on_campus,
        region,
        network_state,
        ssid,
    })
}

fn campus_status(app: &tauri::AppHandle) -> (bool, String, String, Option<String>) {
    use szu_core::campus_network::model::{NetworkConnectionState, NetworkRegion};

    let Some(store) = app.try_state::<szu_core::campus_network::CampusNetworkStore>() else {
        return (false, "none".into(), "unknown".into(), None);
    };
    let Ok(overview) = szu_core::campus_network::service::get_network_overview(&store) else {
        return (false, "none".into(), "unknown".into(), None);
    };
    let region = match overview.region {
        NetworkRegion::None => "none",
        NetworkRegion::Staff => "staff",
        NetworkRegion::Dormitory => "dormitory",
    };
    let state = match overview.state {
        NetworkConnectionState::NoNetwork => "noNetwork",
        NetworkConnectionState::Unknown => "unknown",
        NetworkConnectionState::NotLoggedIn => "notLoggedIn",
        NetworkConnectionState::Connected => "connected",
    };
    (
        overview.region != NetworkRegion::None,
        region.to_owned(),
        state.to_owned(),
        overview.ssid,
    )
}

/// 常量时间比较，避免用长度/前缀差异推断 token。
pub(crate) fn authorized(headers: &HeaderMap, expected: &str) -> bool {
    authorized_with_header(headers, TOKEN_HEADER, expected)
}

/// 按指定请求头校验常量时间 token；不同 overlay 协议可复用同一比较逻辑。
pub(crate) fn authorized_with_header(
    headers: &HeaderMap,
    header_name: &str,
    expected: &str,
) -> bool {
    let Some(actual) = headers.get(header_name).and_then(|value| value.to_str().ok()) else {
        return false;
    };
    let expected = expected.as_bytes();
    let actual = actual.as_bytes();
    if actual.len() != expected.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in actual.iter().zip(expected) {
        diff |= a ^ b;
    }
    diff == 0
}

/// 对等接口的认证 token：由网络密钥派生，只在内存中使用。
pub fn derive_token(network_secret: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("{network_secret}:api:v1").as_bytes());
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn token_is_stable_and_derived_from_the_secret() {
        let a = derive_token("secret-a");
        assert_eq!(a, derive_token("secret-a"));
        assert_ne!(a, derive_token("secret-b"));
        assert_eq!(a.len(), 64);
    }

    #[test]
    fn authorization_requires_the_exact_token() {
        let mut headers = HeaderMap::new();
        assert!(!authorized(&headers, "token"));
        headers.insert(TOKEN_HEADER, HeaderValue::from_static("token"));
        assert!(authorized(&headers, "token"));
        assert!(!authorized(&headers, "other"));
        headers.insert(TOKEN_HEADER, HeaderValue::from_static("token-longer"));
        assert!(!authorized(&headers, "token"));
    }

    #[test]
    fn authorization_with_header_uses_given_header_name() {
        let mut headers = HeaderMap::new();
        headers.insert("x-pair-token", HeaderValue::from_static("pair-token"));
        assert!(authorized_with_header(&headers, "x-pair-token", "pair-token"));
        assert!(!authorized_with_header(&headers, "x-mesh-token", "pair-token"));
        assert!(!authorized(&headers, "pair-token"));
    }
}
