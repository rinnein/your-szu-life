//! 桌面端权限：Windows 的系统隐私开关，以及带通知管理的 Linux 桌面（GNOME/KDE 等）。
//!
//! 桌面系统没有可编程弹出运行时权限的通用接口，状态来自系统设置（Windows 注册表、
//! Linux 会话 D-Bus / 设备节点），“申请”通过打开对应的系统设置页完成。

use super::{PermissionSettingsTarget, PermissionStateView};

/// 当前桌面平台是否有需要用户确认的通知/摄像头/位置权限。
pub(super) fn supported() -> bool {
    #[cfg(target_os = "windows")]
    {
        true
    }
    #[cfg(target_os = "linux")]
    {
        linux::notification_server_available() || linux::desktop_env_has_known_shell()
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        false
    }
}

pub(super) fn states() -> Vec<PermissionStateView> {
    #[cfg(target_os = "windows")]
    {
        windows::states()
    }
    #[cfg(target_os = "linux")]
    {
        linux::states()
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        Vec::new()
    }
}

pub(super) fn open_settings(
    target: PermissionSettingsTarget,
    app: Option<&tauri::AppHandle>,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        windows::open_settings(target, app)
    }
    #[cfg(target_os = "linux")]
    {
        let _ = app;
        linux::open_settings(target)
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = (target, app);
        Err("当前平台没有可打开的系统权限设置".to_string())
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use super::*;
    use super::super::{PermissionId, PermissionStatus};
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    };

    /// 与 `tauri.conf.json` 的 `identifier` 保持一致；Windows 通知设置按 AUMID 存。
    const APP_ID: &str = "in.rinne.your-szu-life";
    const NOTIFICATIONS_SETTINGS: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";
    const PUSH_NOTIFICATIONS_POLICY: &str =
        r"Software\Policies\Microsoft\Windows\CurrentVersion\PushNotifications";
    const PUSH_NOTIFICATIONS: &str = r"Software\Microsoft\Windows\CurrentVersion\PushNotifications";
    const CAPABILITY_STORE: &str =
        r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn reg_dword(subkey: &str, name: &str) -> Option<u32> {
        let subkey = wide(subkey);
        let name = wide(name);
        let mut value = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                &mut value as *mut u32 as *mut std::ffi::c_void,
                &mut size,
            )
        };
        (status == ERROR_SUCCESS).then_some(value)
    }

    fn reg_string(subkey: &str, name: &str) -> Option<String> {
        let subkey = wide(subkey);
        let name = wide(name);
        let mut size = 0u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut size,
            )
        };
        if status != ERROR_SUCCESS || size < 2 {
            return None;
        }
        let mut buffer = vec![0u16; (size as usize).div_ceil(2)];
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buffer.as_mut_ptr() as *mut std::ffi::c_void,
                &mut size,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let len = buffer
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(buffer.len());
        String::from_utf16(&buffer[..len]).ok()
    }

    fn notifications_state() -> PermissionStateView {
        let off = reg_dword(PUSH_NOTIFICATIONS_POLICY, "NoToastApplicationNotification")
            == Some(1)
            || reg_dword(PUSH_NOTIFICATIONS, "ToastEnabled") == Some(0)
            || reg_dword(
                &format!(r"{NOTIFICATIONS_SETTINGS}\{APP_ID}"),
                "Enabled",
            ) == Some(0);
        PermissionStateView {
            id: PermissionId::Notifications,
            status: if off {
                PermissionStatus::Denied
            } else {
                PermissionStatus::Granted
            },
            can_request: false,
            note: off.then(|| "请在 Windows 设置 → 系统 → 通知 中允许本应用发送通知".into()),
        }
    }

    fn capability_state(id: PermissionId, capability: &str, label: &str) -> PermissionStateView {
        let global = reg_string(&format!("{CAPABILITY_STORE}\\{capability}"), "Value");
        let desktop = reg_string(
            &format!("{CAPABILITY_STORE}\\{capability}\\NonPackaged"),
            "Value",
        );
        let unverified = reg_dword(
            &format!("{CAPABILITY_STORE}\\{capability}\\ConsentV2Unverified"),
            "Value",
        );
        let denied = matches!(global.as_deref(), Some("Deny" | "Prompt"))
            || matches!(desktop.as_deref(), Some("Deny" | "Prompt"))
            || unverified == Some(2);
        PermissionStateView {
            id,
            status: if denied {
                PermissionStatus::Denied
            } else {
                PermissionStatus::Granted
            },
            can_request: false,
            note: denied.then(|| format!("请在 Windows 设置 → 隐私和安全性 → {label} 中允许桌面应用访问")),
        }
    }

    pub(super) fn states() -> Vec<PermissionStateView> {
        vec![
            notifications_state(),
            capability_state(PermissionId::Camera, "webcam", "相机"),
            capability_state(PermissionId::Location, "location", "位置"),
        ]
    }

    pub(super) fn open_settings(
        target: PermissionSettingsTarget,
        app: Option<&tauri::AppHandle>,
    ) -> Result<(), String> {
        let Some(app) = app else {
            return Err("缺少应用窗口句柄".to_string());
        };
        let uri = match target {
            PermissionSettingsTarget::App => "ms-settings:appsfeatures",
            PermissionSettingsTarget::Notifications => "ms-settings:notifications",
            PermissionSettingsTarget::Camera => "ms-settings:privacy-webcam",
            PermissionSettingsTarget::Location => "ms-settings:privacy-location",
            PermissionSettingsTarget::InstallPackages
            | PermissionSettingsTarget::ExactAlarm
            | PermissionSettingsTarget::AutoStart
            | PermissionSettingsTarget::BatteryOptimization => {
                return Err("当前平台没有对应的系统权限设置".to_string());
            }
        };
        use tauri_plugin_opener::OpenerExt;
        app.opener()
            .open_url(uri, None::<&str>)
            .map_err(|error| format!("打开系统设置失败: {error}"))
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use super::super::{PermissionId, PermissionStatus};
    use std::process::{Command, Stdio};
    use std::sync::OnceLock;

    pub(super) fn notification_server_available() -> bool {
        static AVAILABLE: OnceLock<bool> = OnceLock::new();
        *AVAILABLE.get_or_init(|| {
            let Ok(connection) = zbus::blocking::Connection::session() else {
                return false;
            };
            connection
                .call_method(
                    Some("org.freedesktop.DBus"),
                    "/org/freedesktop/DBus",
                    Some("org.freedesktop.DBus"),
                    "NameHasOwner",
                    &("org.freedesktop.Notifications",),
                )
                .ok()
                .and_then(|reply| reply.body().deserialize::<bool>().ok())
                .unwrap_or(false)
        })
    }

    fn camera_present() -> bool {
        let Ok(entries) = std::fs::read_dir("/dev") else {
            return false;
        };
        entries.flatten().any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("video")
        })
    }

    fn desktop_env() -> String {
        ["XDG_CURRENT_DESKTOP", "XDG_SESSION_DESKTOP", "DESKTOP_SESSION"]
            .into_iter()
            .filter_map(|key| std::env::var(key).ok())
            .collect::<Vec<_>>()
            .join(":")
            .to_ascii_lowercase()
    }

    /// niri / Hyprland 等合成器以及 DankLinux（DMS/Dux shell）的桌面环境标识。
    pub(super) fn desktop_env_has_known_shell() -> bool {
        let env = desktop_env();
        ["niri", "hyprland", "hypr", "dank", "dms", "dux"]
            .iter()
            .any(|name| env.contains(name))
    }

    fn command_output(program: &str, args: &[&str]) -> Option<String> {
        let output = Command::new(program)
            .args(args)
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        Some(String::from_utf8_lossy(&output.stdout).trim().to_ascii_lowercase())
    }

    fn dms_dnd() -> Option<bool> {
        for binary in ["dms", "dux"] {
            if let Some(output) = command_output(
                binary,
                &["ipc", "call", "notifications", "getDoNotDisturb"],
            ) {
                return match output.as_str() {
                    "true" => Some(true),
                    "false" => Some(false),
                    _ => None,
                };
            }
        }
        None
    }

    fn swaync_dnd() -> Option<bool> {
        match command_output("swaync-client", &["-D"]).as_deref() {
            Some("true") => Some(true),
            Some("false") => Some(false),
            _ => None,
        }
    }

    fn dunst_dnd() -> Option<bool> {
        match command_output("dunstctl", &["is-paused"]).as_deref() {
            Some("true") => Some(true),
            Some("false") => Some(false),
            _ => None,
        }
    }

    fn gnome_banners_enabled() -> Option<bool> {
        if !desktop_env().contains("gnome") {
            return None;
        }
        let output = Command::new("gsettings")
            .args(["get", "org.gnome.desktop.notifications", "show-banners"])
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        match String::from_utf8_lossy(&output.stdout).trim() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    }

    fn dnd_active() -> bool {
        dms_dnd()
            .or_else(swaync_dnd)
            .or_else(dunst_dnd)
            .or_else(|| gnome_banners_enabled().map(|enabled| !enabled))
            .unwrap_or(false)
    }

    pub(super) fn states() -> Vec<PermissionStateView> {
        let notifications = if notification_server_available() {
            let disabled = dnd_active();
            PermissionStateView {
                id: PermissionId::Notifications,
                status: if disabled {
                    PermissionStatus::SystemDisabled
                } else {
                    PermissionStatus::Manual
                },
                can_request: false,
                note: Some(if disabled {
                    "系统勿扰模式已开启，通知可能不会弹出".to_string()
                } else {
                    "请在系统通知设置中允许本应用发送通知".to_string()
                }),
            }
        } else {
            PermissionStateView {
                id: PermissionId::Notifications,
                status: PermissionStatus::Unsupported,
                can_request: false,
                note: Some("当前桌面环境没有检测到通知服务".to_string()),
            }
        };
        let camera = camera_present();
        let camera_state = PermissionStateView {
            id: PermissionId::Camera,
            status: if camera {
                PermissionStatus::Granted
            } else {
                PermissionStatus::Unsupported
            },
            can_request: false,
            note: camera.then(|| "已检测到摄像头设备；访问由桌面环境与 WebView 权限控制".to_string()),
        };
        vec![notifications, camera_state]
    }

    fn notification_settings_commands() -> Vec<(&'static str, Vec<&'static str>)> {
        let env = desktop_env();
        let mut commands = Vec::new();
        if env.contains("gnome") || env.contains("unity") {
            commands.push(("gnome-control-center", vec!["notifications"]));
        }
        if env.contains("kde") || env.contains("plasma") {
            commands.push(("systemsettings", vec!["kcm_notifications"]));
            commands.push(("systemsettings6", vec!["kcm_notifications"]));
            commands.push(("kcmshell6", vec!["kcm_notifications"]));
            commands.push(("systemsettings5", vec!["kcm_notifications"]));
            commands.push(("kcmshell5", vec!["kcm_notifications"]));
        }
        if env.contains("xfce") {
            commands.push(("xfce4-notifyd-config", Vec::new()));
        }
        if env.contains("cinnamon") {
            commands.push(("cinnamon-settings", vec!["notifications"]));
        }
        if env.contains("mate") {
            commands.push(("mate-notification-properties", Vec::new()));
        }
        if env.contains("budgie") {
            commands.push(("budgie-control-center", vec!["notifications"]));
        }
        // 后备尝试常见入口。
        for fallback in [
            ("gnome-control-center", vec!["notifications"]),
            ("systemsettings", vec!["kcm_notifications"]),
            ("kcmshell6", vec!["kcm_notifications"]),
            ("kcmshell5", vec!["kcm_notifications"]),
            ("xfce4-notifyd-config", Vec::new()),
            ("cinnamon-settings", vec!["notifications"]),
        ] {
            if !commands.iter().any(|item| *item == fallback) {
                commands.push(fallback);
            }
        }
        commands
    }

    pub(super) fn open_settings(target: PermissionSettingsTarget) -> Result<(), String> {
        match target {
            PermissionSettingsTarget::Notifications => {
                // DankLinux（DMS/Dux shell）：优先打开设置里的通知页，其次打开通知中心。
                for binary in ["dms", "dux"] {
                    for args in [
                        vec!["ipc", "call", "settings", "openWith", "notifications"],
                        vec!["ipc", "call", "notifications", "open"],
                    ] {
                        if Command::new(binary)
                            .args(&args)
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .status()
                            .is_ok_and(|status| status.success())
                        {
                            return Ok(());
                        }
                    }
                }
                // SwayNotificationCenter：打开通知中心（配置在左侧设置里）。
                if desktop_env_has_known_shell()
                    && Command::new("swaync-client")
                        .args(["-t", "-sw"])
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn()
                        .is_ok()
                {
                    return Ok(());
                }
                for (program, args) in notification_settings_commands() {
                    if Command::new(program)
                        .args(&args)
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn()
                        .is_ok()
                    {
                        return Ok(());
                    }
                }
                Err("未找到可用的系统通知设置入口，请手动打开桌面通知设置".to_string())
            }
            _ => Err("当前桌面环境没有对应的系统权限设置".to_string()),
        }
    }
}
