use std::collections::BTreeSet;

#[test]
fn command_names_match_handlers_manifest_and_local_permissions() {
    let commands: BTreeSet<_> = [
        include_str!("../crates/szu-core/src/activity/commands.rs"),
        include_str!("../crates/szu-app-content/src/app_content/commands.rs"),
        include_str!("../crates/szu-core/src/appearance/commands.rs"),
        include_str!("../crates/szu-core/src/auth/commands.rs"),
        include_str!("../crates/szu-core/src/onboarding/commands.rs"),
        include_str!("../crates/szu-core/src/storage/commands.rs"),
        include_str!("../crates/szu-core/src/settings/commands.rs"),
        include_str!("../crates/szu-ai/src/commands.rs"),
        include_str!("../crates/szu-core/src/campus_network/commands.rs"),
        include_str!("../crates/szu-core/src/demo/commands.rs"),
        include_str!("../crates/szu-core/src/campus_payments/commands.rs"),
        include_str!("../crates/szu-uooc/src/uooc/commands.rs"),
        include_str!("../crates/szu-oj/src/oj/commands.rs"),
        include_str!("../crates/szu-lms/src/lms/commands.rs"),
        include_str!("../crates/szu-signin/src/signin/commands.rs"),
        include_str!("../crates/szu-jxxk/src/jxxk/commands.rs"),
        include_str!("../crates/szu-enrollment/src/enrollment/commands.rs"),
        include_str!("../crates/szu-enrollment/src/enrollment/evaluation/commands.rs"),
        include_str!("../crates/szu-download/src/file_manager/commands.rs"),
        include_str!("../crates/szu-runtime/src/ocr/commands.rs"),
        include_str!("../crates/szu-runtime/src/embedding_model/commands.rs"),
        include_str!("../crates/szu-core/src/notification/commands.rs"),
        include_str!("../crates/szu-core/src/permissions/commands.rs"),
        include_str!("../crates/szu-core/src/startup/commands.rs"),
        include_str!("../crates/szu-core/src/analytics/commands.rs"),
        include_str!("../crates/szu-timetable/src/timetable/commands.rs"),
        include_str!("../crates/szu-todos/src/todos/commands.rs"),
        include_str!("../crates/szu-core/src/netproxy/commands.rs"),
        include_str!("../crates/szu-mesh/src/mesh/commands.rs"),
        include_str!("../crates/szu-mesh/src/mesh/pair_login/commands.rs"),
        include_str!("../crates/szu-mesh/src/settings_sync/commands.rs"),
        include_str!("../crates/szu-core/src/ports/commands.rs"),
    ]
    .into_iter()
    .flat_map(|source| source.lines())
    .filter_map(|line| {
        line.strip_prefix("pub(crate) fn ")
            .or_else(|| line.strip_prefix("pub(crate) async fn "))
            .or_else(|| line.strip_prefix("pub fn "))
            .or_else(|| line.strip_prefix("pub async fn "))
    })
    .filter_map(|line| line.split_once('(').map(|(name, _)| name.to_owned()))
    .chain(
        include_str!("mcp/mod.rs")
            .lines()
            .collect::<Vec<_>>()
            .windows(2)
            .filter_map(|w| {
                if w[0].trim() == "#[tauri::command]" {
                    w[1].split_once("pub fn ")
                        .and_then(|(_, rest)| rest.split_once('('))
                        .map(|(name, _)| name.to_owned())
                } else {
                    None
                }
            }),
    )
    .collect();
    assert!(commands.len() >= 33);
    let handlers: BTreeSet<_> = include_str!("app.rs")
        .lines()
        .filter(|line| !line.contains("initialize"))
        .filter_map(|line| {
            line.split_once("::commands::")
                .or_else(|| line.split_once("crate::mcp::"))
        })
        .map(|(_, name)| name.trim_end_matches(',').trim().to_owned())
        .collect();
    assert_eq!(commands, handlers);
    let manifest: BTreeSet<_> = include_str!("../build.rs")
        .lines()
        // 只解析 `AppManifest::new().commands(&[...])` 中的条目，
        // 避免把 build.rs 里其它字符串（侧车二进制、链接参数等）也算进来。
        .skip_while(|line| !line.contains("AppManifest::new().commands("))
        .take_while(|line| !line.trim_start().starts_with("])"))
        .filter_map(|line| line.trim().strip_prefix('"'))
        .filter_map(|line| line.split_once('"').map(|(name, _)| name.to_owned()))
        .collect();
    assert_eq!(commands, manifest);
    let permissions: BTreeSet<_> = include_str!("../permissions/default.toml")
        .lines()
        .filter_map(|line| line.trim().strip_prefix("\"allow-"))
        .filter_map(|line| line.split_once('"').map(|(name, _)| name.replace('-', "_")))
        .collect();
    assert_eq!(commands, permissions);
}

/// 扫码取景器与签到定位需要相机和地理位置权限；麦克风、屏幕共享等仍交给各平台默认行为。
#[test]
fn webview_permission_allows_camera_and_geolocation_only() {
    use tauri::webview::{PermissionKind, PermissionResponse};

    assert_eq!(
        crate::app::webview_permission(PermissionKind::Camera),
        PermissionResponse::Allow
    );
    assert_eq!(
        crate::app::webview_permission(PermissionKind::Geolocation),
        PermissionResponse::Allow
    );
    assert_eq!(
        crate::app::webview_permission(PermissionKind::Microphone),
        PermissionResponse::Default
    );
    assert_eq!(
        crate::app::webview_permission(PermissionKind::DisplayCapture),
        PermissionResponse::Default
    );
}
