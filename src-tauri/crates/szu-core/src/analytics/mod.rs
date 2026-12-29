//! 匿名使用统计。
//!
//! App Key 由编译期环境变量 `APTABASE_APP_KEY` 注入；为空时 Aptabase 客户端
//! 内部会关闭，不会产生任何网络请求。用户开关存于 `settings.sqlite`，默认开启。
//!
//! 页面浏览由前端经插件的 `track_event` 命令上报；启动/退出这类进程级事件
//! 在这里统一上报，保证它们同样受用户开关控制。

pub mod commands;

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};
use tauri_plugin_aptabase::EventTracker;

use crate::{device, preferences, storage};

/// 匿名安装 ID 的固定长度（十六进制字符数）。
const INSTALLATION_ID_LEN: usize = 16;
/// 账号指纹占用的头部长度；其余部分来自设备指纹。
const ACCOUNT_PREFIX_LEN: usize = 6;
const DEVICE_SUFFIX_LEN: usize = INSTALLATION_ID_LEN - ACCOUNT_PREFIX_LEN;
const INSTALLATION_ID_PROP: &str = "installationId";

pub fn app_key() -> &'static str {
    option_env!("APTABASE_APP_KEY").map(str::trim).unwrap_or("")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AnalyticsSettings {
    pub enabled: bool,
}

impl Default for AnalyticsSettings {
    fn default() -> Self {
        Self { enabled: true }
    }
}

pub fn load() -> AnalyticsSettings {
    preferences::load::<AnalyticsSettings>(preferences::ANALYTICS_ENABLED)
        .ok()
        .flatten()
        .unwrap_or_default()
}

pub fn save(
    app: &AppHandle,
    value: &AnalyticsSettings,
) -> Result<AnalyticsSettings, String> {
    preferences::save(preferences::ANALYTICS_ENABLED, value)?;
    let _ = app.emit("analytics-settings-changed", value);
    Ok(value.clone())
}

/// 当前匿名安装 ID：16 位十六进制，前 6 位来自学号指纹（未登录为全 0），
/// 后 10 位来自设备指纹（桌面 OS machine id / Android ANDROID_ID 的散列）。
pub fn installation_id() -> String {
    let prefix = account_prefix();
    let suffix = device_suffix();
    format!("{prefix}{suffix}")
}

fn account_prefix() -> String {
    match storage::account_fingerprint() {
        Ok(fingerprint) => account_prefix_from_fingerprint(fingerprint.as_deref()),
        Err(_) => account_prefix_from_fingerprint(None),
    }
}

fn account_prefix_from_fingerprint(fingerprint: Option<&str>) -> String {
    match fingerprint {
        Some(fingerprint) if fingerprint.len() >= ACCOUNT_PREFIX_LEN => {
            fingerprint[..ACCOUNT_PREFIX_LEN].to_owned()
        }
        _ => "0".repeat(ACCOUNT_PREFIX_LEN),
    }
}

fn device_suffix() -> String {
    static SUFFIX: OnceLock<String> = OnceLock::new();
    if let Some(suffix) = SUFFIX.get() {
        return suffix.clone();
    }
    if let Some(fingerprint) = device::machine_fingerprint() {
        let suffix = device_suffix_from_seed(&fingerprint);
        return SUFFIX.get_or_init(|| suffix).clone();
    }
    device_suffix_from_seed(&fallback_device_seed())
}

fn fallback_device_seed() -> String {
    if let Ok(Some(value)) = preferences::load::<String>(preferences::ANALYTICS_FALLBACK_ID) {
        let value = value.trim().to_owned();
        if !value.is_empty() {
            return value;
        }
    }
    let value = uuid::Uuid::new_v4().to_string();
    let _ = preferences::save(preferences::ANALYTICS_FALLBACK_ID, &value);
    value
}

fn device_suffix_from_seed(seed: &str) -> String {
    let digest = Sha256::digest(format!("your-szu-life:analytics-device:v1:{seed}").as_bytes());
    let mut out = String::with_capacity(DEVICE_SUFFIX_LEN);
    for byte in digest.iter() {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out.truncate(DEVICE_SUFFIX_LEN);
    out
}

fn with_installation_id(props: Option<serde_json::Value>) -> Option<serde_json::Value> {
    let mut map = match props {
        Some(serde_json::Value::Object(map)) => map,
        None => serde_json::Map::new(),
        Some(_) => {
            log::warn!("统计事件 props 必须是对象，已忽略非对象属性");
            return None;
        }
    };
    map.insert(
        INSTALLATION_ID_PROP.to_owned(),
        serde_json::Value::String(installation_id()),
    );
    Some(serde_json::Value::Object(map))
}

pub fn track(app: &AppHandle, name: &str, props: Option<serde_json::Value>) {
    if !load().enabled {
        return;
    }
    let props = with_installation_id(props);
    if let Err(error) = app.track_event(name, props) {
        log::warn!("发送统计事件 {name} 失败: {error}");
    }
}

pub fn flush(app: &AppHandle) {
    app.flush_events_blocking();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analytics_defaults_to_enabled() {
        assert!(AnalyticsSettings::default().enabled);
    }

    #[test]
    fn installation_id_prefix_follows_account_fingerprint() {
        let fingerprint = "abcdef0123456789";
        assert_eq!(
            account_prefix_from_fingerprint(Some(fingerprint)),
            "abcdef"
        );
        assert_ne!(
            account_prefix_from_fingerprint(Some("1234567890abcdef")),
            account_prefix_from_fingerprint(Some(fingerprint))
        );
        assert_eq!(
            account_prefix_from_fingerprint(None),
            "000000"
        );
        let suffix = device_suffix_from_seed("machine-a");
        assert_eq!(suffix.len(), DEVICE_SUFFIX_LEN);
        assert!(suffix.chars().all(|ch| ch.is_ascii_hexdigit()));
        assert_eq!(suffix, device_suffix_from_seed("machine-a"));
        assert_ne!(suffix, device_suffix_from_seed("machine-b"));
        let id = format!(
            "{}{suffix}",
            account_prefix_from_fingerprint(Some(fingerprint))
        );
        assert_eq!(id.len(), INSTALLATION_ID_LEN);
    }

    #[test]
    fn props_get_installation_id_without_overriding_other_fields() {
        let props = with_installation_id(Some(serde_json::json!({"route": "/"})))
            .expect("应返回对象");
        let map = props.as_object().expect("props 应为对象");
        assert_eq!(map.get("route").and_then(|v| v.as_str()), Some("/"));
        let id = map
            .get(INSTALLATION_ID_PROP)
            .and_then(|v| v.as_str())
            .expect("应带安装 ID");
        assert_eq!(id.len(), INSTALLATION_ID_LEN);
        assert!(id.chars().all(|ch| ch.is_ascii_hexdigit()));
        assert!(with_installation_id(None)
            .and_then(|value| value.get(INSTALLATION_ID_PROP).cloned())
            .is_some());
    }
}
