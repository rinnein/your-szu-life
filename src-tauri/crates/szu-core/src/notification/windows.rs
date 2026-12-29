//! Windows Toast：自定义 XML 负载 + COM 通知激活服务。
//!
//! 独立实现用于支持 Toast 动作按钮、路由参数以及应用退出后的 COM 回调激活。

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Runtime};
use windows::core::{
    implement, ComObject, HSTRING, IInspectable, IUnknown, Interface, PCWSTR, Ref, Result as WinResult,
    BOOL, GUID,
};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{
    ToastActivatedEventArgs, ToastNotification, ToastNotificationManager,
};
use windows::Win32::Foundation::CLASS_E_NOAGGREGATION;
use windows::Win32::System::Com::{
    CoInitializeEx, CoRegisterClassObject, IClassFactory, IClassFactory_Impl, CLSCTX_LOCAL_SERVER,
    COINIT_MULTITHREADED, REGCLS_MULTIPLEUSE,
};
use windows::Win32::UI::Notifications::{
    INotificationActivationCallback, INotificationActivationCallback_Impl,
    NOTIFICATION_USER_INPUT_DATA,
};

use super::NotificationPayload;

/// 固定通知激活 COM 类的 CLSID（任意唯一 GUID；与 AUMID 绑定）。
const ACTIVATOR_CLSID: GUID = GUID::from_u128(0xA6E8_F1B2_5C3D_4E7F_9A10_B2C3D4E5F607);
const ACTIVATOR_CLSID_TEXT: &str = "{A6E8F1B2-5C3D-4E7F-9A10-B2C3D4E5F607}";
const LOCAL_SERVER_ARG: &str = "--notification-activation";

type ActivationHandler = Box<dyn Fn(&str) + Send + Sync>;

static HANDLER: OnceLock<ActivationHandler> = OnceLock::new();
static LIVE_TOASTS: Mutex<VecDeque<ToastNotification>> = Mutex::new(VecDeque::new());
static LAST_DELIVERY: Mutex<Option<(String, Instant)>> = Mutex::new(None);

const MAX_LIVE_TOASTS: usize = 32;

fn dispatch_activation(args: &str) {
    // COM Activate 与 ToastNotification.Activated 可能同时到达，按参数做短时间去重。
    {
        let Ok(mut last) = LAST_DELIVERY.lock() else {
            return;
        };
        if let Some((previous, at)) = last.as_ref() {
            if previous == args && at.elapsed() < Duration::from_secs(2) {
                return;
            }
        }
        *last = Some((args.to_owned(), Instant::now()));
    }
    if let Some(handler) = HANDLER.get() {
        handler(args);
    }
}

#[implement(IClassFactory, INotificationActivationCallback)]
struct ToastActivator;

impl IClassFactory_Impl for ToastActivator_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<'_, IUnknown>,
        riid: *const GUID,
        ppv: *mut *mut c_void,
    ) -> WinResult<()> {
        if !outer.is_null() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let object = ComObject::new(ToastActivator);
        let unknown: IUnknown = object.into_interface();
        unsafe { Interface::query(&unknown, riid, ppv) }.ok()
    }

    fn LockServer(&self, _lock: BOOL) -> WinResult<()> {
        Ok(())
    }
}

impl INotificationActivationCallback_Impl for ToastActivator_Impl {
    fn Activate(
        &self,
        _app_user_model_id: &PCWSTR,
        invoked_args: &PCWSTR,
        _data: *const NOTIFICATION_USER_INPUT_DATA,
        _count: u32,
    ) -> WinResult<()> {
        let args = if invoked_args.is_null() {
            String::new()
        } else {
            String::from_utf16_lossy(unsafe { invoked_args.as_wide() })
        };
        dispatch_activation(&args);
        Ok(())
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn write_registry_string(subkey: &str, name: &str, value: &str) -> Result<(), String> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
        REG_OPTION_NON_VOLATILE, REG_SZ,
    };

    let subkey = wide(subkey);
    let mut key: HKEY = std::ptr::null_mut();
    let mut disposition = 0u32;
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            std::ptr::null(),
            &mut key,
            &mut disposition,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(format!("创建注册表键失败: {status}"));
    }
    let name = wide(name);
    let value = wide(value);
    let status = unsafe {
        RegSetValueExW(
            key,
            name.as_ptr(),
            0,
            REG_SZ,
            value.as_ptr() as *const u8,
            (value.len() * 2) as u32,
        )
    };
    unsafe { RegCloseKey(key) };
    if status != ERROR_SUCCESS {
        return Err(format!("写入注册表值失败: {status}"));
    }
    Ok(())
}

fn register_identity(identifier: &str, display_name: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

    let app_id = wide(identifier);
    let result = unsafe { SetCurrentProcessExplicitAppUserModelID(app_id.as_ptr()) };
    if result != 0 {
        log::warn!("设置 Windows AppUserModelID 失败: 0x{result:08x}");
    }
    let exe = std::env::current_exe()
        .map_err(|error| format!("读取当前程序路径失败: {error}"))?;
    let command = format!("\"{}\" {LOCAL_SERVER_ARG}", exe.display());

    let aumid_key = format!(r"Software\Classes\AppUserModelId\{identifier}");
    write_registry_string(&aumid_key, "DisplayName", display_name)?;
    write_registry_string(&aumid_key, "CustomActivator", ACTIVATOR_CLSID_TEXT)?;

    let clsid_key = format!(r"Software\Classes\CLSID\{ACTIVATOR_CLSID_TEXT}");
    write_registry_string(&clsid_key, "", "your-szu-life notification activator")?;
    write_registry_string(&format!("{clsid_key}\\LocalServer32"), "", &command)?;
    Ok(())
}

fn start_activator_server() {
    let _ = std::thread::Builder::new()
        .name("windows-toast-activator".into())
        .spawn(|| unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let factory: IClassFactory = ComObject::new(ToastActivator).into_interface();
            match CoRegisterClassObject(
                &ACTIVATOR_CLSID,
                &factory,
                CLSCTX_LOCAL_SERVER,
                REGCLS_MULTIPLEUSE,
            ) {
                Ok(_cookie) => {
                    log::info!("Windows 通知激活 COM 服务已注册");
                    loop {
                        std::thread::park();
                    }
                }
                Err(error) => {
                    log::warn!("注册 Windows 通知激活 COM 服务失败: {error}");
                }
            }
        });
}

/// 启动时注册 AUMID/CLSID 并上线通知激活 COM 服务。
pub(super) fn initialize(app: AppHandle) {
    let identifier = app.config().identifier.clone();
    let display_name = app
        .config()
        .product_name
        .clone()
        .unwrap_or_else(|| identifier.clone());
    if let Err(error) = register_identity(&identifier, &display_name) {
        log::warn!("注册 Windows 通知身份失败: {error}");
    }
    let _ = HANDLER.set(Box::new(move |args: &str| {
        super::deliver_activation(&app, args);
    }));
    start_activator_server();
}

fn xml_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(character),
        }
    }
    out
}

fn build_toast_xml(payload: &NotificationPayload, activation_args: &str) -> String {
    let title = xml_escape(&payload.title);
    let body = if payload.body.is_empty() {
        String::new()
    } else {
        format!("<text>{}</text>", xml_escape(&payload.body))
    };
    let action = payload
        .action_label
        .as_deref()
        .map(str::trim)
        .filter(|label| !label.is_empty())
        .map(|label| {
            format!(
                r#"<actions><action content="{}" arguments="{}" activationType="foreground"/></actions>"#,
                xml_escape(label),
                xml_escape(activation_args)
            )
        })
        .unwrap_or_default();
    format!(
        r#"<toast launch="{}" activationType="foreground"><visual><binding template="ToastGeneric"><text>{title}</text>{body}</binding></visual>{action}</toast>"#,
        xml_escape(activation_args)
    )
}

fn retain_toast(toast: ToastNotification) {
    if let Ok(mut toasts) = LIVE_TOASTS.lock() {
        while toasts.len() >= MAX_LIVE_TOASTS {
            toasts.pop_front();
        }
        toasts.push_back(toast);
    }
}

/// 发送一条 Windows Toast；正文点击与动作按钮都携带同一路由参数。
pub(super) fn show<R: Runtime>(
    app: &AppHandle<R>,
    payload: &NotificationPayload,
) -> Result<(), String> {
    let activation_args = payload
        .route
        .as_deref()
        .map(str::trim)
        .filter(|route| route.starts_with('/'))
        .unwrap_or("open");
    let xml = build_toast_xml(payload, activation_args);
    let document = XmlDocument::new().map_err(|error| format!("创建 Toast XML 失败: {error}"))?;
    document
        .LoadXml(&HSTRING::from(xml))
        .map_err(|error| format!("解析 Toast XML 失败: {error}"))?;
    let toast = ToastNotification::CreateToastNotification(&document)
        .map_err(|error| format!("创建 Toast 通知失败: {error}"))?;
    let fallback_args = activation_args.to_owned();
    let handler = TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, info| {
        let args = info
            .as_ref()
            .and_then(|info| info.cast::<ToastActivatedEventArgs>().ok())
            .and_then(|args| args.Arguments().ok())
            .map(|args| args.to_string_lossy())
            .filter(|args| !args.is_empty())
            .unwrap_or_else(|| fallback_args.clone());
        dispatch_activation(&args);
        Ok(())
    });
    toast
        .Activated(&handler)
        .map_err(|error| format!("绑定 Toast 点击事件失败: {error}"))?;
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(
        app.config().identifier.clone(),
    ))
    .map_err(|error| format!("创建 Toast 通知器失败: {error}"))?;
    notifier
        .Show(&toast)
        .map_err(|error| format!("显示 Toast 通知失败: {error}"))?;
    retain_toast(toast);
    Ok(())
}
