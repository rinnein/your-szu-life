use super::settings::{self, NotificationSettings};
use tauri::AppHandle;

#[tauri::command]
pub fn get_notification_settings(app: AppHandle) -> NotificationSettings {
    settings::load(&app)
}

#[tauri::command]
pub fn save_notification_settings(
    app: AppHandle,
    settings: NotificationSettings,
) -> Result<NotificationSettings, String> {
    settings::save(&app, &settings)
}

#[tauri::command]
pub fn set_application_focus(focused: bool) {
    super::set_foreground_focused(focused);
}

/// 前端消费最近一次系统通知点击留下的待跳转路由。
#[tauri::command]
pub fn take_pending_notification_activation() -> Option<String> {
    super::take_pending_notification_activation()
}
