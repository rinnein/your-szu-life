use super::{
    model::Mode,
    protocol::{Error, Failure, Result},
};
#[cfg(not(target_os = "android"))]
use cookie_store::RawCookie;
use cookie_store::{CookieDomain, CookieStore};
use reqwest_cookie_store::CookieStoreMutex;
use std::sync::Arc;
pub const VPN: &str = "https://webvpn.szu.edu.cn/";
pub const VPN_NAMES: [&str; 3] = ["_webvpn_key", "webvpn_username", "webvpn_username_NS_Sig"];
pub const SELECTION_TARGET: &str =
    "https://bkxk.webvpn.szu.edu.cn/xsxkapp/sys/xsxkapp/*default/index.do";
pub use szu_core::storage::model::EnrollmentSecrets as Secrets;
pub fn vpn_url(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && url
            .host_str()
            .is_some_and(|h| h == "webvpn.szu.edu.cn" || h.ends_with(".webvpn.szu.edu.cn"))
        && url.username().is_empty()
        && url.password().is_none()
}
pub fn auth_url(target: &str) -> Result<reqwest::Url> {
    let target = reqwest::Url::parse(target)
        .map_err(|_| Error::new(Failure::Protocol, "无效的 WebVPN 地址"))?;
    if !vpn_url(&target) {
        return Err(Error::new(Failure::Protocol, "仅允许学校 WebVPN 地址"));
    }
    let mut callback =
        reqwest::Url::parse("https://webvpn.szu.edu.cn/users/auth/cas/callback").unwrap();
    callback
        .query_pairs_mut()
        .append_pair("url", target.as_str());
    let mut auth =
        reqwest::Url::parse("https://authserver-443.webvpn.szu.edu.cn/authserver/login").unwrap();
    auth.query_pairs_mut()
        .append_pair("service", callback.as_str());
    Ok(auth)
}
pub fn jar(raw: &str) -> Result<Arc<CookieStoreMutex>> {
    szu_core::webview_cookies::load_jar(raw).map_err(Error::from)
}
pub fn serialize(jar: &CookieStoreMutex) -> Result<String> {
    szu_core::webview_cookies::serialize_jar(jar).map_err(Error::from)
}
pub fn merge(target: &Arc<CookieStoreMutex>, source: &CookieStoreMutex) -> Result<()> {
    let target_owner = target;
    let source_owner = source;
    let source = source.lock().unwrap();
    let mut target = target.lock().unwrap();
    for c in source.iter_unexpired() {
        let host = match &c.domain {
            CookieDomain::HostOnly(h) | CookieDomain::Suffix(h) => h,
            _ => continue,
        };
        if let Ok(url) = format!("https://{host}/").parse() {
            let _ = target.insert(c.clone(), &url);
        }
    }
    drop(target);
    drop(source);
    let scope = szu_core::webview_cookies::Scope::new(
        szu_core::webview_cookies::Kind::Webvpn,
        &[VPN, "https://bkxk.webvpn.szu.edu.cn/", SELECTION_TARGET],
    )
    .map_err(Error::from)?;
    szu_core::webview_cookies::merge_native(target_owner, source_owner, scope).map_err(Error::from)
}
pub fn client(jar: Arc<CookieStoreMutex>) -> Result<reqwest::blocking::Client> {
    #[cfg(target_os = "android")]
    szu_core::platform_tls::initialize_platform_verifier().map_err(Error::from)?;
    szu_core::netproxy::blocking_client_builder()
        .cookie_provider(szu_core::webview_cookies::http_provider(jar))
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(20))
        .connect_timeout(std::time::Duration::from_secs(5))
        .user_agent("Mozilla/5.0 SZULife/0.3")
        .build()
        .map_err(|_| Error::new(Failure::Network, "无法建立网络连接"))
}
fn gateway_response(status: reqwest::StatusCode, location: &str, body: &str) -> bool {
    if status.is_redirection() {
        return !location.contains("/users/")
            && !location.contains("authserver")
            && location.contains("xsxkapp");
    }
    status.is_success()
        && body.contains("xsxkapp")
        && !body.contains("loginPwd")
        && !body.contains("/users/auth/cas")
}
fn gateway_cookies(raw: &str) -> Result<Arc<CookieStoreMutex>> {
    let jar = jar(raw)?;
    let target: reqwest::Url = SELECTION_TARGET.parse().unwrap();
    let names: Vec<String> = jar
        .lock()
        .unwrap()
        .get_request_values(&target)
        .map(|(n, _)| n.to_string())
        .collect();
    if !VPN_NAMES.iter().all(|n| names.iter().any(|x| x == n)) {
        return Err(Error::new(Failure::Needs2fa, "需2FA验证"));
    }
    Ok(jar)
}
fn gateway_request(
    client: &reqwest::blocking::Client,
    target: reqwest::Url,
) -> Result<reqwest::blocking::Response> {
    client
        .get(target)
        .send()
        .map_err(|_| Error::new(Failure::Network, "WebVPN 暂时无法连接"))
}
fn gateway_validated(
    response: Result<reqwest::blocking::Response>,
) -> Result<bool> {
    let response = response?;
    let status = response.status();
    let location = response
        .headers()
        .get("location")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    if status.as_u16() >= 500 {
        return Err(Error::new(Failure::Network, "WebVPN 暂时不可用"));
    }
    Ok(gateway_response(status, &location, &response.text().unwrap_or_default()))
}
pub fn gateway_valid(raw: &str) -> Result<bool> {
    let jar = gateway_cookies(raw)?;
    let client = client(jar)?;
    gateway_validated(gateway_request(&client, SELECTION_TARGET.parse().unwrap()))
}
/// 从认证窗口捕获 WebVPN 会话 Cookie。
pub fn capture_vpn(window: &tauri::WebviewWindow, urls: &[&str]) -> Result<String> {
    #[cfg(not(target_os = "android"))]
    let mut jar = CookieStore::default();
    #[cfg(not(target_os = "android"))]
    let allowed = |host: &str, name: &str| {
        VPN_NAMES.contains(&name)
            && (host == "szu.edu.cn"
                || host == "webvpn.szu.edu.cn"
                || host.ends_with(".webvpn.szu.edu.cn"))
    };
    #[cfg(target_os = "android")]
    {
        let scope = szu_core::webview_cookies::Scope::new(
            szu_core::webview_cookies::Kind::Gateway,
            urls,
        )
        .map_err(Error::from)?;
        let snapshot = szu_core::webview_cookies::capture(window, &scope).map_err(Error::from)?;
        let jar = szu_core::webview_cookies::project(snapshot, scope).map_err(Error::from)?;
        return serialize(jar.as_ref());
    }
    #[cfg(target_os = "linux")]
    for u in urls {
        for (domain, header) in super::linux_cookies::read(window, u).map_err(Error::from)? {
            let mut raw = RawCookie::parse(header)
                .map_err(|_| Error::new(Failure::Protocol, "Cookie格式无效"))?
                .into_owned();
            if !allowed(domain.trim_start_matches('.'), raw.name()) {
                continue;
            }
            if !domain.starts_with('.') {
                raw.unset_domain();
            }
            let _ = jar.insert_raw(&raw, &u.parse().unwrap());
        }
    }
    #[cfg(not(any(target_os = "android", target_os = "linux")))]
    for u in urls {
        let url: reqwest::Url = u.parse().unwrap();
        for c in window
            .cookies_for_url(url.clone())
            .map_err(|_| Error::new(Failure::Protocol, "无法捕获认证Cookie"))?
        {
            if !allowed(c.domain().unwrap_or(url.host_str().unwrap()), c.name()) {
                continue;
            }
            let raw = RawCookie::parse(c.to_string())
                .map_err(|_| Error::new(Failure::Protocol, "Cookie格式无效"))?;
            let _ = jar.insert_raw(&raw, &url);
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        serialize(&CookieStoreMutex::new(jar))
    }
}
pub fn school_jar(secrets: &Secrets, mode: Mode, fresh: bool) -> Result<Arc<CookieStoreMutex>> {
    let raw = match mode {
        Mode::Campus => &secrets.campus,
        Mode::Webvpn => &secrets.webvpn,
    };
    let school = jar(if fresh { "" } else { raw })?;
    if mode == Mode::Webvpn {
        merge(&school, jar(&secrets.vpn)?.as_ref())?;
    }
    Ok(school)
}

pub fn matches_account(raw: &str, student: &str, campus_card: &str) -> Result<bool> {
    let jar = jar(raw)?;
    let target = "https://bkxk.webvpn.szu.edu.cn/".parse().unwrap();
    let jar = jar.lock().unwrap();
    let username = jar
        .get_request_values(&target)
        .find(|(n, _)| *n == "webvpn_username")
        .map(|(_, v)| v.to_owned())
        .unwrap_or_default();
    let decoded = reqwest::Url::parse(&format!("https://localhost/?value={username}"))
        .ok()
        .and_then(|u| u.query_pairs().next().map(|(_, v)| v.into_owned()))
        .unwrap_or_default();
    Ok([username.as_str(), decoded.as_str()].iter().any(|value| {
        !value.is_empty()
            && (*value == student || (!campus_card.is_empty() && *value == campus_card))
    }))
}

#[derive(Clone)]
pub struct SharedSchool {
    pub client: super::client::Client,
    pub generation: u64,
    pub gateway_seed: String,
    pub logged_out: bool,
}

pub fn gateway_only(source: &CookieStoreMutex) -> Result<String> {
    let mut target = CookieStore::default();
    let native = szu_core::webview_cookies::native_snapshot(source);
    let source = source.lock().unwrap();
    for cookie in source
        .iter_unexpired()
        .filter(|c| VPN_NAMES.contains(&c.name()))
    {
        let host = match &cookie.domain {
            CookieDomain::HostOnly(h) | CookieDomain::Suffix(h) => h,
            _ => continue,
        };
        if let Ok(url) = format!("https://{host}/").parse() {
            let _ = target.insert(cookie.clone(), &url);
        }
    }
    let http = serialize(&CookieStoreMutex::new(target))?;
    if let Some((snapshot, _)) = native {
        let scope = szu_core::webview_cookies::Scope::new(
            szu_core::webview_cookies::Kind::Gateway,
            &[VPN, "https://bkxk.webvpn.szu.edu.cn/"],
        )
        .map_err(Error::from)?;
        let keys = snapshot.http_keys.clone();
        let cookies: Vec<_> = snapshot
            .cookies
            .into_iter()
            .filter(|c| scope.allows(c))
            .collect();
        return szu_core::webview_cookies::SessionEnvelope::encode(
            http,
            szu_core::webview_cookies::Snapshot {
                http_keys: keys.map(|keys| {
                    keys.into_iter()
                        .filter(|key| cookies.iter().any(|c| c.identity() == *key))
                        .collect()
                }),
                cookies,
            },
            scope,
        )
        .map_err(Error::from);
    }
    Ok(http)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cookie_store::RawCookie;

    #[test]
    fn gateway_response_rejects_auth_login_pages() {
        let ok = reqwest::StatusCode::OK;
        let redirect = reqwest::StatusCode::FOUND;
        assert!(gateway_response(ok, "", "<html>xsxkapp 选课首页</html>"));
        assert!(!gateway_response(
            ok,
            "",
            "<html>loginPwd vtoken 统一认证 xsxkapp</html>"
        ));
        assert!(!gateway_response(
            ok,
            "",
            "<html>loginPwd 统一认证</html>"
        ));
        assert!(!gateway_response(ok, "", "<html>/users/auth/cas xsxkapp</html>"));
        assert!(gateway_response(
            redirect,
            "https://bkxk.webvpn.szu.edu.cn/xsxkapp/sys/xsxkapp/*default/index.do",
            ""
        ));
        assert!(!gateway_response(
            redirect,
            "https://webvpn.szu.edu.cn/users/auth/cas?url=xsxkapp",
            ""
        ));
        assert!(!gateway_response(reqwest::StatusCode::UNAUTHORIZED, "", "xsxkapp"));
    }
    #[test]
    fn gateway_cookies_require_all_vpn_names() {
        assert_eq!(
            gateway_cookies("").unwrap_err().kind,
            Failure::Needs2fa
        );
        let jar = jar("").unwrap();
        let url: reqwest::Url = SELECTION_TARGET.parse().unwrap();
        {
            let mut guard = jar.lock().unwrap();
            for name in VPN_NAMES {
                let raw = RawCookie::parse(format!("{name}=value; Path=/; Secure"))
                    .unwrap()
                    .into_owned();
                guard.insert_raw(&raw, &url).unwrap();
            }
        }
        assert!(gateway_cookies(&serialize(&jar).unwrap()).is_ok());
    }
    #[test]
    fn gateway_validated_rejects_login_page_and_accepts_selection_page() {
        let client = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            for body in [
                "<html>xsxkapp 选课首页</html>",
                "<html>loginPwd vtoken xsxkapp</html>",
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                use std::io::{Read as _, Write as _};
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
        let url: reqwest::Url = format!("http://{addr}/").parse().unwrap();
        assert_eq!(
            gateway_validated(gateway_request(&client, url.clone())).unwrap(),
            true
        );
        assert_eq!(
            gateway_validated(gateway_request(&client, url)).unwrap(),
            false
        );
        server.join().unwrap();
    }
}

