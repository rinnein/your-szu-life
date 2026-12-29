use super::{load, save, AnalyticsSettings};
use tauri::AppHandle;

#[tauri::command]
pub fn get_analytics_settings() -> AnalyticsSettings {
    load()
}

#[tauri::command]
pub fn save_analytics_settings(
    app: AppHandle,
    settings: AnalyticsSettings,
) -> Result<AnalyticsSettings, String> {
    save(&app, &settings)
}

/// 前端统计事件的统一入口：校验 props 形状并补上匿名安装 ID。
#[tauri::command]
pub fn track_analytics_event(
    app: AppHandle,
    name: String,
    props: Option<serde_json::Value>,
) -> Result<(), String> {
    if !super::load().enabled {
        return Ok(());
    }
    if let Some(props) = &props {
        if !props.is_object() {
            return Err("props must be null or an object".to_owned());
        }
    }
    super::track(&app, &name, props);
    Ok(())
}
