use super::{
    client::{Client, LOGIN},
    model::{SessionStatus, TaskStatus},
    session, Service,
};
use std::{sync::Arc, time::Duration};
use tauri::{Manager, WebviewWindow};
use tokio_util::sync::CancellationToken;

pub struct Attempt {
    pub label: String,
    parent: String,
    pub token: CancellationToken,
}

/// 粘贴登录占位的固定 label，用于错误回滚时辨认自己占的位。
const COOKIE_LOGIN_PLACEHOLDER: &str = "uooc-cookie-placeholder";

pub fn local_parent(parent: &WebviewWindow) -> Result<(), String> {
    trusted_local_page(
        parent,
        Some("/study/uooc"),
        "请从应用内的 UOOC 页面打开登录",
    )
}

pub fn local_app_parent(parent: &WebviewWindow) -> Result<(), String> {
    trusted_local_page(parent, None, "请从应用内页面管理 AI 连接配置")
}

fn trusted_local_page(
    parent: &WebviewWindow,
    _path: Option<&str>,
    message: &str,
) -> Result<(), String> {
    if parent.label() != "main" && !parent.label().starts_with("feature-") {
        return Err(message.into());
    }
    Ok(())
}

pub async fn open(service: Arc<Service>, parent: WebviewWindow) -> Result<(), String> {
    local_parent(&parent)?;
    let (label, token, epoch) = {
        let mut runtime = service.runtime.lock().unwrap();
        if let Some(attempt) = &runtime.login {
            if let Some(window) = parent.app_handle().get_webview_window(&attempt.label) {
                let _ = window.set_focus();
            }
            return Ok(());
        }
        runtime.epoch += 1;
        runtime.session_cancel.cancel();
        runtime.session_cancel = CancellationToken::new();
        super::checkin::cancel_locked(&mut runtime, &[], "正在重新登录 UOOC");
        runtime.snapshot.progress.clear();
        runtime.snapshot.checkins.clear();
        Service::freeze(
            &mut runtime,
            TaskStatus::AwaitingLogin,
            "等待 UOOC 登录完成",
        );
        runtime.snapshot.session = SessionStatus::LoggingIn;
        runtime.snapshot.message = "请在官方窗口完成登录，成功后会自动返回".into();
        let label = format!("uooc-login-{}", uuid::Uuid::new_v4());
        let token = CancellationToken::new();
        runtime.login = Some(Attempt {
            label: label.clone(),
            parent: parent.label().into(),
            token: token.clone(),
        });
        service.publish(&mut runtime);
        (label, token, runtime.epoch)
    };
    let _ = service.sync_platform();
    #[cfg(target_os = "android")]
    let navigation = {
        let owner = Arc::downgrade(&service);
        let failure_owner = owner.clone();
        let expected_label = label.clone();
        let failure_label = label.clone();
        let current = token.clone();
        super::user_agent::AndroidNavigation::new(
            parent.app_handle().clone(),
            label.clone(),
            move || {
                if current.is_cancelled() {
                    return false;
                }
                owner.upgrade().is_some_and(|service| {
                    service.runtime.lock().ok().is_some_and(|runtime| {
                        runtime.epoch == epoch
                            && runtime
                                .login
                                .as_ref()
                                .is_some_and(|attempt| attempt.label == expected_label)
                    })
                })
            },
            move || {
                if let Some(service) = failure_owner.upgrade() {
                    let mut runtime = service.runtime.lock().unwrap();
                    if runtime.epoch == epoch
                        && runtime
                            .login
                            .as_ref()
                            .is_some_and(|attempt| attempt.label == failure_label)
                    {
                        runtime.snapshot.message =
                            "UOOC 访问模式切换失败，请关闭登录窗口后重试".into();
                        service.publish(&mut runtime);
                    }
                }
            },
        )
    };
    let result = (|| {
        let builder = tauri::WebviewWindowBuilder::new(
            parent.app_handle(),
            &label,
            tauri::WebviewUrl::External("about:blank".parse().unwrap()),
        )
        .title("UOOC 官方登录");
        #[cfg(not(target_os = "android"))]
        let builder = super::desktop_browser(builder, parent.app_handle(), &label);
        #[cfg(target_os = "android")]
        let builder = builder
            .on_navigation(move |url| navigation.navigate(url))
            .activity_name("FeatureActivity")
            .created_by_activity_name(parent.activity_name().map_err(|_| "无法确认 UOOC 父窗口")?);
        builder
            .build()
            .map_err(|_| "无法创建 UOOC 登录窗口".to_owned())
    })();
    let window = match result {
        Ok(window) => window,
        Err(error) => {
            window_closed(&service, &label);
            return Err(error);
        }
    };
    let restoring = window.clone();
    let jar = service.client().jar.clone();
    let lease = service.native_session.clone().lock_owned().await;
    let restored = tauri::async_runtime::spawn_blocking(move || {
        let _lease = lease;
        session::install(&restoring, &jar, false)
    })
    .await
    .map_err(|_| "无法恢复 UOOC Cookie".to_owned())
    .and_then(|v| v);
    if let Err(error) = restored {
        service.change(|s| s.message = error.clone());
        let _ = window.destroy();
        window_closed(&service, &label);
        return Err(error);
    }
    if token.is_cancelled() {
        let _ = window.destroy();
        return Ok(());
    }
    if window.navigate(LOGIN.parse().unwrap()).is_err() {
        let _ = window.destroy();
        window_closed(&service, &label);
        return Err("无法打开 UOOC 官网".into());
    }
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::select! { biased; _ = token.cancelled() => break, _ = tokio::time::sleep(Duration::from_secs(2)) => {} }
            let capturing = window.clone();
            let jar =
                match tauri::async_runtime::spawn_blocking(move || session::capture(&capturing))
                    .await
                {
                    Ok(Ok(jar)) => jar,
                    _ => {
                        service.change(|s| {
                            s.message =
                                "无法完整读取 UOOC 原生会话，已有保存数据仍保留，请重试".into()
                        });
                        break;
                    }
                };
            // 登录成功的判据：页面里已有 UOOC 会话 cookie，且能用 user() 验证。
            // capture() 会把同名但 path 不同的 cookie 全部抓进 jar，服务端可能
            // 只认其中一个；拆成候选逐个验证，与粘贴登录走同一套逻辑。
            let candidates = session::split_session_candidates(&jar);
            let mut verified = None;
            for candidate in candidates {
                let Ok(client) = Client::new(candidate).map(Arc::new) else {
                    continue;
                };
                if let Ok(user) = client.user(&token).await {
                    verified = Some((client, user));
                    break;
                }
            }
            let Some((client, user)) = verified else {
                continue;
            };
            match complete(&service, client, user, epoch, &token, Some(window.clone())) {
                Ok(_) => {
                    let _ = parent.set_focus();
                    return;
                }
                Err(error) if error == "登录已取消或已被新的登录尝试取代" => break,
                Err(_) => continue, // save_session 失败时错误已写进快照，继续轮询重试
            }
        }
        let _ = window.destroy();
        window_closed(&service, &label);
    });
    Ok(())
}

/// 两种登录方式共用的成功收尾：先作废另一条尝试，再保存会话并切换 Ready。
pub(super) fn complete(
    service: &Arc<Service>,
    client: Arc<Client>,
    user: super::model::User,
    epoch: u64,
    token: &CancellationToken,
    login_window: Option<WebviewWindow>,
) -> Result<super::model::Snapshot, String> {
    {
        let mut runtime = service.runtime.lock().unwrap();
        if runtime.epoch != epoch || token.is_cancelled() {
            return Err("登录已取消或已被新的登录尝试取代".into());
        }
        if let Err(error) = service.save_session(&client) {
            runtime.snapshot.message = error.clone();
            service.publish(&mut runtime);
            return Err(error);
        }
        *service.client.write().unwrap() = client;
        runtime.snapshot.user = Some(user);
        runtime.snapshot.courses.clear();
        runtime.snapshot.session = SessionStatus::Ready;
        runtime.snapshot.message.clear();
        // 作废任何在途的 webview 登录轮询。
        if let Some(attempt) = runtime.login.take() {
            attempt.token.cancel();
        }
        service.publish(&mut runtime);
    }
    if let Ok(Some(fingerprint)) = szu_core::storage::account_fingerprint() {
        let _ = szu_core::preferences::save(
            szu_core::preferences::UOOC_LOGIN_PENDING,
            &fingerprint,
        );
    }
    szu_core::settings_sync_signal::mark_dirty(szu_core::settings_sync_items::UOOC_SESSION);
    if let Some(window) = login_window {
        let _ = window.destroy();
    }
    let refresh_service = service.clone();
    tauri::async_runtime::spawn(async move {
        let _ = refresh_service.refresh().await;
        refresh_service.full_qa_sync().await;
    });
    Ok(service.snapshot())
}

/// 抢占粘贴登录的互斥占位：已有 webview/粘贴登录在进行时拒绝，否则占住
/// `runtime.login` 并推进 epoch，使在途的 webview 轮询失效。
fn claim_cookie_login(service: &Arc<Service>, parent: &str, cancel: &CancellationToken) -> Result<u64, String> {
    let mut runtime = service.runtime.lock().unwrap();
    if runtime.login.is_some() {
        return Err("UOOC 官方窗口正在登录，请先关闭后再试".into());
    }
    runtime.epoch = runtime.epoch.wrapping_add(1);
    let epoch = runtime.epoch;
    runtime.login = Some(Attempt {
        label: COOKIE_LOGIN_PLACEHOLDER.into(),
        parent: parent.to_owned(),
        token: cancel.clone(),
    });
    runtime.snapshot.session = SessionStatus::LoggingIn;
    runtime.snapshot.message = "正在验证粘贴的 Cookie…".into();
    service.publish(&mut runtime);
    Ok(epoch)
}

/// 粘贴 cookie 登录：解析 → `user()` 验证 → 装回本机 WebView → 共用成功收尾。
///
/// 与 webview 登录互斥：整个验证期间用 `runtime.login` 占位，任何第二条登录
/// 路径都会因 `runtime.login.is_some()` 被拒；成功时由 `complete` 作废占位，
/// 失败时这里自己清理占位并把状态退回 `LoginRequired`。
pub async fn login_with_cookies(
    service: Arc<Service>,
    window: WebviewWindow,
    raw: String,
) -> Result<super::model::Snapshot, String> {
    let cancel = CancellationToken::new();
    let epoch = claim_cookie_login(&service, window.label(), &cancel)?;
    let result = async {
        let jars = tauri::async_runtime::spawn_blocking(move || session::parse_pasted(&raw))
            .await
            .map_err(|_| "解析 Cookie 失败".to_owned())??;
        // 同名 cookie 的每个值各是一个候选；服务端只认其中一个，逐个用
        // user() 验证，取第一个真正能登录的（401 就换下一个候选）。
        let mut last_error = "Cookie 无效或已过期，请重新复制".to_owned();
        let mut verified = None;
        for jar in jars {
            if !session::has_session_cookie(&jar) {
                continue;
            }
            let Ok(client) = Client::new(jar).map(Arc::new) else {
                continue;
            };
            match client.user(&cancel).await {
                Ok(user) => {
                    verified = Some((client, user));
                    break;
                }
                Err(super::client::Error::Unauthorized) => continue,
                Err(other) => {
                    last_error = format!("验证 Cookie 失败：{}", other.message());
                }
            }
        }
        let (client, user) = verified.ok_or(last_error)?;
        let install_window = window.clone();
        let install_jar = client.jar.clone();
        tauri::async_runtime::spawn_blocking(move || {
            session::install(&install_window, &install_jar, false)
        })
        .await
        .map_err(|_| "无法把 Cookie 写入本机 WebView".to_owned())??;
        complete(&service, client, user, epoch, &cancel, None)
    }
    .await;
    if result.is_err() {
        let mut runtime = service.runtime.lock().unwrap();
        if runtime
            .login
            .as_ref()
            .is_some_and(|attempt| attempt.label == COOKIE_LOGIN_PLACEHOLDER)
        {
            runtime.login.take();
            cancel.cancel();
            runtime.epoch = runtime.epoch.wrapping_add(1);
            runtime.snapshot.session = SessionStatus::LoginRequired;
            runtime.snapshot.message.clear();
            service.publish(&mut runtime);
        }
    }
    result
}

pub fn window_closed(service: &Arc<Service>, label: &str) {
    let attempt = {
        let mut runtime = service.runtime.lock().unwrap();
        if !runtime
            .login
            .as_ref()
            .is_some_and(|a| a.label == label || a.parent == label)
        {
            return;
        }
        let attempt = runtime.login.take().unwrap();
        attempt.token.cancel();
        runtime.epoch += 1;
        runtime.snapshot.session = SessionStatus::LoginRequired;
        if runtime.snapshot.message.starts_with("请在官方") {
            runtime.snapshot.message = "UOOC 登录已取消".into();
        }
        service.publish(&mut runtime);
        attempt
    };
    if let Some(app) = &service.app {
        if attempt.label != label {
            if let Some(window) = app.get_webview_window(&attempt.label) {
                let _ = window.destroy();
            }
        }
        if let Some(parent) = app.get_webview_window(&attempt.parent) {
            let _ = parent.set_focus();
        }
    }
}

pub async fn logout(service: Arc<Service>, window: WebviewWindow) -> Result<(), String> {
    let attempt;
    {
        let mut runtime = service.runtime.lock().unwrap();
        runtime.epoch += 1;
        runtime.session_cancel.cancel();
        runtime.session_cancel = CancellationToken::new();
        Service::freeze(&mut runtime, TaskStatus::Stopped, "已退出 UOOC 登录");
        super::checkin::cancel_locked(&mut runtime, &[], "已退出 UOOC 登录");
        runtime.snapshot.progress.clear();
        runtime.snapshot.checkins.clear();
        for task in &mut runtime.snapshot.tasks {
            task.desired_running = false;
        }
        attempt = runtime.login.take();
        if let Some(attempt) = &attempt {
            attempt.token.cancel();
        }
        runtime.snapshot.session = SessionStatus::LoginRequired;
        runtime.snapshot.user = None;
        runtime.snapshot.courses.clear();
        runtime.snapshot.message.clear();
        service.publish(&mut runtime);
    }
    let _ = service.sync_platform();
    if let Some(attempt) = attempt {
        if let Some(login) = window.app_handle().get_webview_window(&attempt.label) {
            let _ = login.destroy();
        }
    }
    let old = service.client();
    *service.client.write().unwrap() = Arc::new(Client::new(session::load(None)?)?);
    service
        .credentials
        .delete_uooc_session()
        .map_err(|_| "无法清除 UOOC 安全存储")?;
    let _ = szu_core::preferences::save(
        szu_core::preferences::UOOC_LOGIN_PENDING,
        &String::new(),
    );
    szu_core::settings_sync_signal::mark_dirty(
        szu_core::settings_sync_items::UOOC_SESSION,
    );
    let lease = service.native_session.clone().lock_owned().await;
    tauri::async_runtime::spawn_blocking(move || {
        let _lease = lease;
        let native = session::capture(&window)?;
        session::install(&window, &native, true)?;
        session::install(&window, &old.jar, true)
    })
    .await
    .map_err(|_| "无法清除 UOOC 网页会话".to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::uooc::tests::{root, service_test};
    use cookie_store::RawCookie;

    #[test]
    fn cookie_login_placeholder_blocks_a_second_login_attempt() {
        let service = service_test(root());
        let first = CancellationToken::new();
        // 真实走一次抢占：第一条登录占住 runtime.login。
        assert!(claim_cookie_login(&service, "main", &first).is_ok());
        assert_eq!(
            service.runtime.lock().unwrap().login.as_ref().unwrap().label,
            COOKIE_LOGIN_PLACEHOLDER
        );
        // 第二次抢占必须被真实函数拒绝，而不是靠手动塞状态自证。
        let second = CancellationToken::new();
        let error = claim_cookie_login(&service, "main", &second).unwrap_err();
        assert_eq!(error, "UOOC 官方窗口正在登录，请先关闭后再试");
        assert!(service.runtime.lock().unwrap().login.is_some());
        // 被拒的第二次不能推进 epoch、也不能取消第一条的 token。
        assert!(!first.is_cancelled());
        assert!(!second.is_cancelled());
    }

    #[test]
    fn complete_rejects_stale_epoch_without_changing_state() {
        let service = service_test(root());
        let client = Arc::new(Client::new(session::load(None).unwrap()).unwrap());
        let user = super::super::model::User {
            id: "42".into(),
            name: "Test".into(),
        };
        let token = CancellationToken::new();
        let before = service.snapshot();
        let result = complete(&service, client, user, before.revision + 999, &token, None);
        assert!(result.is_err());
        assert_eq!(service.snapshot().session, before.session);
    }

    #[test]
    fn session_cookie_detection_accepts_real_uooc_cookies() {
        // 名字取自真实会话快照（vault runtime.uooc.session）：登录票据
        // uooc_auth 与 HttpOnly 的 JSESSID 都是 SessionEnd cookie。
        for raw in [
            "uooc_auth=test-only; Path=/; Domain=www.uooc.net.cn",
            "JSESSID=test-only; HttpOnly; Path=/; Domain=www.uooc.net.cn",
        ] {
            let jar = reqwest_cookie_store::CookieStoreMutex::default();
            assert!(!session::has_session_cookie(&jar));
            jar.lock()
                .unwrap()
                .insert_raw(
                    &RawCookie::parse(raw).unwrap(),
                    &"https://www.uooc.net.cn/".parse().unwrap(),
                )
                .unwrap();
            assert!(session::has_session_cookie(&jar), "{raw}");
        }
    }

    #[test]
    fn session_cookie_detection_ignores_unrelated_cookies() {
        let jar = reqwest_cookie_store::CookieStoreMutex::default();
        for (raw, url) in [
            ("csrf=test-only; Path=/", "https://example.org/"),
            // sid 只是旧测试夹具里的名字，官网并不下发，不能当登录态。
            ("sid=test-only; Path=/", "https://www.uooc.net.cn/"),
            ("uooc_auth=; Path=/", "https://www.uooc.net.cn/"),
        ] {
            jar.lock()
                .unwrap()
                .insert_raw(&RawCookie::parse(raw).unwrap(), &url.parse().unwrap())
                .unwrap();
        }
        assert!(!session::has_session_cookie(&jar));
    }
}
