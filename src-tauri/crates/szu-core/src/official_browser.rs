//! 独立官网窗口的桌面工具栏。Android 使用 NativeWebViewChrome。
use tauri::Manager;

pub(crate) const OFFICIAL_RETURN: &str = "https://szu-return.invalid/close";
pub(crate) const OFFICIAL_BRIDGE: &str = include_str!("official_bridge.js");

/// 仅用于未注册其他导航拦截器的独立窗口，关闭请求绑定创建时的窗口标签。
pub fn desktop_browser<'a>(
    builder: tauri::WebviewWindowBuilder<'a, tauri::Wry, tauri::AppHandle>,
    app: &tauri::AppHandle,
    label: &str,
) -> tauri::WebviewWindowBuilder<'a, tauri::Wry, tauri::AppHandle> {
    let app = app.clone();
    let label = label.to_owned();
    builder
        .initialization_script(OFFICIAL_BRIDGE)
        .on_navigation(move |url| {
            if url.as_str() != OFFICIAL_RETURN {
                return true;
            }
            let app = app.clone();
            let label = label.clone();
            tauri::async_runtime::spawn_blocking(move || {
                if let Some(window) = app.get_webview_window(&label) {
                    let _ = window.destroy();
                }
            });
            false
        })
}
