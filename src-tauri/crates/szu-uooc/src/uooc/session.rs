#[cfg(not(target_os = "android"))]
use super::client::LOGIN;
use super::client::ORIGIN;
#[cfg(not(target_os = "android"))]
use cookie_store::RawCookie;
use cookie_store::{CookieDomain, CookieStore};
use reqwest_cookie_store::CookieStoreMutex;
use std::sync::Arc;

#[cfg(not(target_os = "android"))]
const URLS: [&str; 5] = [
    LOGIN,
    ORIGIN,
    "https://www.uooc.net.cn/home",
    "https://www.uooc.net.cn/home/member/user",
    "https://www.uooc.net.cn/home/course/list",
];
fn allowed_domain(domain: &str) -> bool {
    matches!(
        domain.trim_start_matches('.'),
        "www.uooc.net.cn" | "uooc.net.cn"
    )
}
fn allowed(cookie: &cookie_store::Cookie<'_>) -> bool {
    match &cookie.domain {
        CookieDomain::HostOnly(host) => host == "www.uooc.net.cn",
        CookieDomain::Suffix(domain) => allowed_domain(domain),
        _ => false,
    }
}
pub fn load(raw: Option<&str>) -> Result<Arc<CookieStoreMutex>, String> {
    let stored = szu_core::webview_cookies::load_jar(raw.unwrap_or(""))?;
    if let Some((snapshot, scope)) = szu_core::webview_cookies::native_snapshot(&stored) {
        if scope.kind != szu_core::webview_cookies::Kind::Uooc {
            return Err("UOOC 会话范围无效".into());
        }
        snapshot
            .validate(&szu_core::webview_cookies::Scope::uooc())
            .map_err(String::from)?;
    }
    let mut jar = CookieStore::default();
    for cookie in stored
        .lock()
        .map_err(|_| "UOOC 会话不可用")?
        .iter_any()
        .filter(|c| allowed(c) && !c.is_expired())
    {
        let _ = jar.insert(cookie.clone(), &ORIGIN.parse().unwrap());
    }
    let jar = Arc::new(CookieStoreMutex::new(jar));
    szu_core::webview_cookies::copy_snapshot(&stored, &jar);
    Ok(jar)
}
pub fn serialize(jar: &CookieStoreMutex) -> Result<String, String> {
    szu_core::webview_cookies::serialize_jar(jar)
}

/// 把用户粘贴的 cookie 文本解析成若干候选 UOOC 会话 jar。
///
/// 浏览器 Cookie 头里同名 cookie 可能出现多次（UOOC 的 `uooc_auth` 就会），
/// 而服务端只认其中一个，可用的是哪个不固定；cookie jar 同名又只能存一条。
/// 因此为每个同名会话 cookie 的每个值各生成一个候选 jar，交给调用方用
/// `user()` 逐个验证，取真正能登录的那个。
///
/// 支持三种格式：浏览器 Cookie 请求头（`a=1; b=2`）、cookie_store JSON、
/// 本应用的 `SessionEnvelope` JSON（可能带 webview 快照）、Netscape 文件。
pub fn parse_pasted(raw: &str) -> Result<Vec<Arc<CookieStoreMutex>>, String> {
    const MISSING: &str = "未找到 UOOC 登录 Cookie，请确认复制完整";
    // 粘贴文本上限：防止恶意/误粘贴超长内容在候选笛卡尔积里放大成内存与请求风暴。
    if raw.len() > 16 * 1024 {
        return Err("Cookie 内容过长，请只复制 UOOC 站点的 Cookie".into());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(MISSING.into());
    }
    if trimmed.starts_with("# Netscape HTTP Cookie File") {
        return parse_netscape(trimmed);
    }
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        // JSON：优先本应用的 envelope（含 webview 快照），再试 cookie_store 裸 JSON。
        let http = if trimmed.starts_with('{') {
            // `decode` 对不是 envelope 的 JSON 对象会返回 Err；裸对象也交给
            // load_jar 按 cookie_store JSON 试，不把 decode 的解析错误当失败。
            match szu_core::webview_cookies::SessionEnvelope::decode(trimmed) {
                Ok(Some(envelope)) => envelope.http_jar,
                _ => trimmed.to_owned(),
            }
        } else {
            trimmed.to_owned()
        };
        let jar = load(Some(&http))?;
        let candidates = split_session_candidates(&jar);
        if candidates.is_empty() {
            return Err(MISSING.into());
        }
        return Ok(candidates);
    }
    let base: reqwest::Url = ORIGIN.parse().expect("fixed origin");
    // name -> 该名字出现过的所有值（保序、去重）。
    let mut values: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for pair in trimmed.split(';') {
        let pair = pair.trim();
        if pair.is_empty() {
            continue;
        }
        let Some((name, value)) = pair.split_once('=') else {
            continue;
        };
        let name = name.trim();
        let value = value.trim();
        if name.is_empty()
            || value.is_empty()
            || name.len() > 256
            || value.len() > 4096
            || name.chars().any(|c| c.is_control() || c.is_whitespace())
            || value.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            continue;
        }
        let set_cookie = format!("{name}={value}; Domain=www.uooc.net.cn; Path=/; Secure");
        let Ok(cookie) = cookie_store::Cookie::parse(set_cookie, &base) else {
            continue;
        };
        if !allowed(&cookie) {
            continue;
        }
        let name = cookie.name().to_owned();
        let entry = values.entry(name).or_default();
        if !entry.iter().any(|old| old == value) {
            entry.push(value.to_owned());
        }
    }
    if !SESSION_COOKIE_NAMES
        .iter()
        .any(|name| values.contains_key(*name))
    {
        return Err(MISSING.into());
    }
    Ok(build_candidates(values, &base))
}

/// 候选 jar 上限：粘贴大量同名值时笛卡尔积会爆炸，每个候选都要发一次
/// `user()` 请求，必须封顶，否则登录会长时间卡在互斥占位上。
const MAX_SESSION_CANDIDATES: usize = 32;

/// name -> 所有可选值，生成笛卡尔积候选 jar：每个会话 cookie 只放一个值，
/// 其它 cookie 固定用第一个。这样同名但 path 不同的 cookie 不会并存。
fn build_candidates(
    values: std::collections::BTreeMap<String, Vec<String>>,
    base: &reqwest::Url,
) -> Vec<Arc<CookieStoreMutex>> {
    // 会话 cookie 的每个值都要试；其它 cookie 固定用唯一值。
    let mut session_names: Vec<&str> = SESSION_COOKIE_NAMES
        .iter()
        .copied()
        .filter(|name| values.contains_key(*name))
        .collect();
    session_names.sort_unstable();
    let mut candidates: Vec<Arc<CookieStoreMutex>> = vec![];
    // 用索引笛卡尔积枚举所有同名会话 cookie 组合。
    let mut combo = vec![0usize; session_names.len()];
    loop {
        let mut store = CookieStore::default();
        for (name, pairs) in &values {
            let value = if let Some(pos) = session_names.iter().position(|n| n == name) {
                &pairs[combo[pos]]
            } else {
                &pairs[0]
            };
            let set_cookie = format!("{name}={value}; Domain=www.uooc.net.cn; Path=/; Secure");
            if let Ok(cookie) = cookie_store::Cookie::parse(set_cookie, base) {
                let _ = store.insert(cookie, base);
            }
        }
        candidates.push(Arc::new(CookieStoreMutex::new(store)));
        if candidates.len() >= MAX_SESSION_CANDIDATES {
            return candidates;
        }
        // 递增混合基计数器。
        let mut pos = session_names.len();
        while pos > 0 {
            pos -= 1;
            combo[pos] += 1;
            if combo[pos] < values[session_names[pos]].len() {
                break;
            }
            combo[pos] = 0;
            if pos == 0 {
                return candidates;
            }
        }
    }
}

/// 把 `capture()` 抓到的 jar 拆成若干候选：同名会话 cookie 可能因为 path 不同
/// 在 WebView 里并存（旧值与网站新值同时存在），cookie_store 会把它们全部
/// 发给服务端导致 401。拆成「每个会话名只保留一个值」的候选，让调用方用
/// `user()` 逐个验证，挑出真正可用的那个。
pub fn split_session_candidates(jar: &CookieStoreMutex) -> Vec<Arc<CookieStoreMutex>> {
    let base: reqwest::Url = ORIGIN.parse().expect("fixed origin");
    let mut values: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    {
        let Ok(inner) = jar.lock() else {
            return vec![];
        };
        for cookie in inner.iter_any() {
            if !allowed(cookie) || cookie.is_expired() {
                continue;
            }
            let name = cookie.name().to_owned();
            let value = cookie.value().to_owned();
            if value.is_empty() {
                continue;
            }
            let entry = values.entry(name).or_default();
            if !entry.contains(&value) {
                entry.push(value);
            }
        }
    }
    if !SESSION_COOKIE_NAMES
        .iter()
        .any(|name| values.contains_key(*name))
    {
        return vec![];
    }
    build_candidates(values, &base)
}

fn parse_netscape(raw: &str) -> Result<Vec<Arc<CookieStoreMutex>>, String> {
    let base: reqwest::Url = ORIGIN.parse().expect("fixed origin");
    let mut jar = CookieStore::default();
    for line in raw.lines().skip(1) {
        let fields: Vec<_> = line.split('\t').collect();
        if fields.len() != 7 {
            continue;
        }
        let domain = fields[0].trim_start_matches('.');
        let path = fields[2];
        let expires = fields[4];
        let name = fields[5];
        let value = fields[6];
        if !allowed_domain(domain) || name.is_empty() || value.is_empty() {
            continue;
        }
        let mut set_cookie = format!("{name}={value}; Domain={domain}; Path={path}; Secure");
        if expires != "0" {
            if let Ok(seconds) = expires.parse::<i64>() {
                if let Ok(date) = time::OffsetDateTime::from_unix_timestamp(seconds) {
                    let formatted = date
                        .format(&time::format_description::well_known::Rfc2822)
                        .unwrap_or_default();
                    if !formatted.is_empty() {
                        set_cookie.push_str(&format!("; Expires={formatted}"));
                    }
                }
            }
        }
        let Ok(cookie) = cookie_store::Cookie::parse(set_cookie, &base) else {
            continue;
        };
        if allowed(&cookie) {
            let _ = jar.insert(cookie, &base);
        }
    }
    let jar = Arc::new(CookieStoreMutex::new(jar));
    let candidates = split_session_candidates(&jar);
    if candidates.is_empty() {
        return Err("未找到 UOOC 登录 Cookie，请确认复制完整".into());
    }
    Ok(candidates)
}

/// UOOC 官网登录成功后下发的会话 cookie。
///
/// `uooc_auth` 是登录票据，`JSESSID` 是 HttpOnly 的会话 cookie；两者都是
/// SessionEnd、域名 `www.uooc.net.cn`。真实会话快照里就是这两枚，测试夹具
/// 里早年用的 `sid` 从来不是官网下发的名字，不能拿来判断登录态。
const SESSION_COOKIE_NAMES: [&str; 2] = ["uooc_auth", "JSESSID"];

/// 捕获到的会话里是否已有 UOOC 登录态 cookie。
/// 登录成功与否只看这些 cookie 是否存在，不再拿落地页 URL/path 当门槛。
pub fn has_session_cookie(jar: &CookieStoreMutex) -> bool {
    jar.lock()
        .map(|inner| {
            inner.iter_any().any(|cookie| {
                allowed(cookie)
                    && SESSION_COOKIE_NAMES.contains(&cookie.name())
                    && !cookie.value().is_empty()
                    && !cookie.is_expired()
            })
        })
        .unwrap_or(false)
}

pub fn capture(window: &tauri::WebviewWindow) -> Result<Arc<CookieStoreMutex>, String> {
    #[cfg(not(target_os = "android"))]
    let mut jar = CookieStore::default();
    #[cfg(target_os = "android")]
    {
        let scope = szu_core::webview_cookies::Scope::uooc();
        return szu_core::webview_cookies::project(
            szu_core::webview_cookies::capture(window, &scope)?,
            scope,
        );
    }
    #[cfg(not(target_os = "android"))]
    for url in URLS {
        for cookie in window
            .cookies_for_url(url.parse().unwrap())
            .map_err(|_| "无法读取 UOOC Cookie")?
        {
            if !allowed_domain(cookie.domain().unwrap_or("www.uooc.net.cn")) {
                continue;
            }
            let raw = RawCookie::parse(cookie.to_string()).map_err(|_| "UOOC Cookie 格式无效")?;
            let _ = jar.insert_raw(&raw, &url.parse().unwrap());
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        Ok(Arc::new(CookieStoreMutex::new(jar)))
    }
}

pub fn install(
    window: &tauri::WebviewWindow,
    jar: &CookieStoreMutex,
    delete: bool,
) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        let scope = szu_core::webview_cookies::Scope::uooc();
        if delete {
            return szu_core::webview_cookies::clear(window, &scope);
        }
        if let Some(envelope) = szu_core::webview_cookies::SessionEnvelope::decode(&serialize(jar)?)? {
            return szu_core::webview_cookies::replace(window, &scope, &envelope.webview);
        }
        // 与桌面端一致：先按 name 删除 WebView 里的同名会话 cookie（跨 path），
        // 避免旧值与新值并存导致服务端收到两个 uooc_auth。
        let mut patches: Vec<szu_core::webview_cookies::Patch> = vec![];
        if let Ok(snapshot) = szu_core::webview_cookies::capture(window, &scope) {
            for cookie in snapshot.cookies.iter().filter(|c| {
                allowed_domain(&c.domain) && SESSION_COOKIE_NAMES.contains(&c.name.as_str())
            }) {
                patches.push(szu_core::webview_cookies::Patch {
                    cookie: cookie.clone(),
                    remove: true,
                });
            }
        }
        let records = jar
            .lock()
            .map_err(|_| "UOOC 会话不可用")?
            .iter_any()
            .filter(|c| allowed(c))
            .map(|c| szu_core::webview_cookies::Patch {
                cookie: szu_core::webview_cookies::CookieRecord::from_stored(c)
                    .expect("allowed cookie domain"),
                remove: false,
            })
            .collect::<Vec<_>>();
        patches.extend(records);
        return szu_core::webview_cookies::apply(window, &scope, &patches);
    }
    #[cfg(not(target_os = "android"))]
    {
        // Cookie 按其 (name, domain, path) 三元组唯一标识：只 set_cookie 会把
        // 值写到 Set-Cookie 自己的 path 下，Website 早先用另一个 path 设的同名
        // cookie 不会被覆盖，两者并存后 Cookie 头里就出现两个 uooc_auth，
        // 服务端只认其中一个，另一个会让登录失败。注入前按 name 清掉 WebView
        // 里所有同名 UOOC cookie（跨 path/domain），再写入新值。
        if !delete {
            clear_named_cookies(window, &["uooc_auth", "JSESSID"]);
        }
        let cookies: Vec<RawCookie<'static>> = jar
            .lock()
            .map_err(|_| "UOOC 会话不可用")?
            .iter_any()
            .filter(|c| allowed(c))
            .map(|cookie| {
                let mut raw: RawCookie<'static> = cookie.clone().into();
                if delete {
                    raw.set_max_age(time::Duration::ZERO);
                    raw.set_expires(time::OffsetDateTime::UNIX_EPOCH);
                }
                raw
            })
            .collect();
        #[cfg(not(target_os = "android"))]
        for raw in cookies {
            let cookie = tauri::webview::cookie::Cookie::parse(raw.to_string())
                .map_err(|_| "UOOC Cookie 格式无效")?
                .into_owned();
            window
                .set_cookie(cookie)
                .map_err(|_| "无法恢复 UOOC Cookie")?;
        }
        Ok(())
    }
}

/// 删除 WebView 里所有名字在 `names` 内的 UOOC cookie，不管它的 domain/path。
/// 读失败不阻塞注入（清不掉时最坏仍是并存，后续 user() 会挑出可用的）。
#[cfg(not(target_os = "android"))]
fn clear_named_cookies(window: &tauri::WebviewWindow, names: &[&str]) {
    let Ok(existing) = window.cookies() else {
        return;
    };
    for mut cookie in existing {
        let name = cookie.name().to_owned();
        if !names.contains(&name.as_str()) {
            continue;
        }
        // 只删 UOOC 域名下的同名 cookie：JSESSID 是常见的 Java session 名，
        // window.cookies() 覆盖所有站点，不能因为同名就删掉别的系统会话。
        let Some(domain) = cookie.domain() else {
            continue;
        };
        if !allowed_domain(domain) {
            continue;
        }
        cookie.set_domain(domain.to_owned());
        let path = cookie.path().map(str::to_owned);
        if let Some(path) = path {
            cookie.set_path(path);
        }
        cookie.make_removal();
        let _ = window.delete_cookie(cookie);
    }
}

#[cfg(test)]
mod pasted_tests {
    use super::*;

    fn jar_values(jar: &Arc<CookieStoreMutex>, name: &str) -> Vec<String> {
        jar.lock()
            .unwrap()
            .iter_any()
            .filter(|c| c.name() == name)
            .map(|c| c.value().to_owned())
            .collect()
    }

    #[test]
    fn parse_pasted_keeps_every_duplicate_session_cookie_as_a_candidate() {
        // 同名 uooc_auth  Whoever 可用由服务端验证决定，解析器只负责全部保留。
        let jars = parse_pasted(
            " uooc_auth=first; ignored=; formhash=/center/course/learn; \
             uooc_auth=second; JSESSID=abc123; bad=va lue; noequals ",
        )
        .unwrap();
        assert_eq!(jars.len(), 2, "两个 uooc_auth 值应产生两个候选");
        let auth_values: Vec<Vec<String>> = jars
            .iter()
            .map(|jar| jar_values(jar, "uooc_auth"))
            .collect();
        assert!(auth_values.contains(&vec!["first".into()]));
        assert!(auth_values.contains(&vec!["second".into()]));
        // 非同名 cookie 在候选里都在，非法项都被过滤。
        for jar in &jars {
            assert_eq!(jar_values(jar, "JSESSID"), vec!["abc123"]);
            assert_eq!(jar_values(jar, "formhash"), vec!["/center/course/learn"]);
            assert!(jar_values(jar, "bad").is_empty());
            assert!(jar_values(jar, "noequals").is_empty());
            assert!(has_session_cookie(jar));
        }
    }

    #[test]
    fn parse_pasted_candidates_handle_multiple_duplicated_session_names() {
        // uooc_auth 与 JSESSID 各两个值 → 2×2 = 4 个候选。
        let jars = parse_pasted("uooc_auth=a1; uooc_auth=a2; JSESSID=j1; JSESSID=j2").unwrap();
        assert_eq!(jars.len(), 4);
        let mut combos: Vec<(String, String)> = jars
            .iter()
            .map(|jar| {
                (
                    jar_values(jar, "uooc_auth")[0].clone(),
                    jar_values(jar, "JSESSID")[0].clone(),
                )
            })
            .collect();
        combos.sort();
        assert_eq!(
            combos,
            vec![
                ("a1".into(), "j1".into()),
                ("a1".into(), "j2".into()),
                ("a2".into(), "j1".into()),
                ("a2".into(), "j2".into()),
            ]
        );
    }

    #[test]
    fn parse_pasted_accepts_cookie_store_json_and_rejects_missing_session_cookie() {
        let json = r#"[{"raw_cookie":"uooc_auth=abc; Path=/; Domain=www.uooc.net.cn","path":["/",true],"domain":{"Suffix":"www.uooc.net.cn"},"expires":"SessionEnd"}]"#;
        let jars = parse_pasted(json).unwrap();
        assert_eq!(jars.len(), 1);
        assert!(has_session_cookie(&jars[0]));
        assert!(parse_pasted("formhash=x; phone_account=y").is_err());
    }

    #[test]
    fn parse_pasted_splits_json_with_duplicate_session_cookie() {
        // cookie_store JSON 里两个不同 path 的 uooc_auth 必须拆成候选，
        // 否则 reqwest 会把两个都发给服务端导致 401。
        let json = r#"[
            {"raw_cookie":"uooc_auth=path-home; Path=/home; Domain=www.uooc.net.cn","path":["/home",true],"domain":{"Suffix":"www.uooc.net.cn"},"expires":"SessionEnd"},
            {"raw_cookie":"uooc_auth=path-root; Path=/; Domain=www.uooc.net.cn","path":["/",true],"domain":{"Suffix":"www.uooc.net.cn"},"expires":"SessionEnd"}
        ]"#;
        let jars = parse_pasted(json).unwrap();
        assert_eq!(jars.len(), 2);
        let mut values: Vec<String> = jars
            .iter()
            .map(|jar| jar_values(jar, "uooc_auth")[0].clone())
            .collect();
        values.sort();
        assert_eq!(values, vec!["path-home".to_owned(), "path-root".to_owned()]);
        for jar in &jars {
            assert_eq!(jar_values(jar, "uooc_auth").len(), 1);
        }
    }

    #[test]
    fn split_session_candidates_separates_same_name_cookies_with_different_paths() {
        // capture() 抓到的 jar 里同名 uooc_auth 会因 path 不同而并存；
        // 必须拆成每个只含一个值的候选，否则 cookie_store 会把两个都发给服务端。
        let mut store = CookieStore::default();
        let base: reqwest::Url = ORIGIN.parse().unwrap();
        for raw in [
            "uooc_auth=path-home; Path=/home; Domain=www.uooc.net.cn",
            "uooc_auth=path-root; Path=/; Domain=www.uooc.net.cn",
            "JSESSID=j1; Path=/; Domain=www.uooc.net.cn",
        ] {
            let cookie = cookie_store::Cookie::parse(raw, &base).unwrap();
            let _ = store.insert(cookie, &base);
        }
        let jar = Arc::new(CookieStoreMutex::new(store));
        assert_eq!(jar.lock().unwrap().iter_any().count(), 3, "原始 jar 里三条并存");

        let candidates = split_session_candidates(&jar);
        assert_eq!(candidates.len(), 2);
        let mut values: Vec<String> = candidates
            .iter()
            .map(|c| jar_values(c, "uooc_auth")[0].clone())
            .collect();
        values.sort();
        assert_eq!(values, vec!["path-home".to_owned(), "path-root".to_owned()]);
        for candidate in &candidates {
            assert_eq!(jar_values(candidate, "uooc_auth").len(), 1);
            assert_eq!(jar_values(candidate, "JSESSID"), vec!["j1"]);
        }
    }

    #[test]
    fn parse_pasted_accepts_netscape_cookie_file() {
        let netscape = "# Netscape HTTP Cookie File\n\
            www.uooc.net.cn\tFALSE\t/\tTRUE\t0\tuooc_auth\tabc123\n";
        let jars = parse_pasted(netscape).unwrap();
        assert_eq!(jars.len(), 1);
        assert!(has_session_cookie(&jars[0]));
    }
}
