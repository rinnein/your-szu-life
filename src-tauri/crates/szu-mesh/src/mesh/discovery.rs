//! 公共中继启动时把 EasyTier 发现协议解析成实际端点列表。
//!
//! EasyTier 内建的 `resolve_txt_endpoint` 对 TXT 记录里的空格分隔 URL 列表只随机取一个，
//! SRV/HTTP 同样只取一个，因此含多端点的发现域每次只用到其中一个。这里在装配公共中继
//! peer 列表前自行展开全部候选、去重并加入配置；递归展开 `txt/srv/http(s)`，用 visited
//! 环检测与深度上限防止循环请求，展开端点总数也有上限，超出时保留原始发现 URL 让
//! EasyTier 自己解析。

use std::collections::HashSet;

use async_trait::async_trait;

mod hickory;
pub(crate) use hickory::HickoryHttpFetch;

/// 发现协议递归展开深度上限（原样保留 EasyTier 上游环检测之外的额外约束）。
pub(crate) const MAX_DISCOVERY_DEPTH: usize = 3;
/// 展开得到的实际端点总数上限；超出时后续发现域写回原始 URL。
pub(crate) const MAX_DISCOVERED_PEERS: usize = 10;
/// 单次 DNS/HTTP 发现请求超时。
const DISCOVERY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// 可注入的发现协议数据源；测试用假实现，生产用 [`HickoryHttpFetch`]。
#[async_trait]
pub(crate) trait DiscoveryFetch: Send + Sync {
    /// 解析 `txt://domain`：返回 TXT 记录里的全部候选 URL（空格分隔）。
    async fn resolve_txt(&self, domain: &str) -> Result<Vec<String>, String>;
    /// 解析 `srv://domain`：返回 SRV 记录展开出的全部 `<proto>://host:port` URL。
    async fn resolve_srv(&self, domain: &str) -> Result<Vec<String>, String>;
    /// 解析 `http(s)://...`：返回响应体/Location 里的全部候选 URL。
    async fn resolve_http(&self, url: &str) -> Result<Vec<String>, String>;
}

fn is_discovery_scheme(scheme: &str) -> bool {
    matches!(scheme, "txt" | "srv" | "http" | "https")
}

fn scheme_of(raw: &str) -> Option<String> {
    reqwest::Url::parse(raw)
        .ok()
        .map(|url| url.scheme().to_ascii_lowercase())
}

/// 展开过程的可变状态：`expanded` 保序去重，`seen` 去重索引，`visited` 防环。
struct ExpandState {
    expanded: Vec<String>,
    seen: HashSet<String>,
    visited: HashSet<String>,
}

/// 展开 `peers`：发现协议递归解析为实际端点，去重、限深、限量；超限或失败时写回原始发现 URL。
pub(crate) async fn expand_discovery_peers(
    peers: &[String],
    fetch: &dyn DiscoveryFetch,
) -> Vec<String> {
    let mut state = ExpandState {
        expanded: Vec::new(),
        seen: HashSet::new(),
        visited: HashSet::new(),
    };

    for raw in peers {
        let raw = raw.trim();
        let Some(scheme) = scheme_of(raw) else {
            log::warn!("忽略非法的预置 peer: {raw}");
            continue;
        };
        if !is_discovery_scheme(&scheme) {
            // 具体端点直接保留（重复项去重）。
            if super::node::validate_peer_uri(raw).is_some() && state.seen.insert(raw.to_owned()) {
                state.expanded.push(raw.to_owned());
            }
            continue;
        }
        expand_one(raw, raw, 0, fetch, &mut state).await;
    }
    state.expanded
}

/// 递归展开一个发现 URL。
///
/// `original` 是触发超限的那一层发现 URL（写回它）；`depth` 从 0 开始。
async fn expand_one(
    url: &str,
    original: &str,
    depth: usize,
    fetch: &dyn DiscoveryFetch,
    state: &mut ExpandState,
) {
    if depth >= MAX_DISCOVERY_DEPTH {
        log::warn!("发现协议展开深度达到上限 {MAX_DISCOVERY_DEPTH}，写回原 URL: {original}");
        push_original(original, state);
        return;
    }
    if !state.visited.insert(url.to_owned()) {
        // 环：不再重复请求，但保留该发现域，交给 EasyTier 自己解析。
        log::warn!("发现协议环检测命中，写回原 URL: {original}");
        push_original(original, state);
        return;
    }

    let scheme = scheme_of(url).unwrap_or_default();
    let candidates = match scheme.as_str() {
        "txt" => match reqwest::Url::parse(url) {
            Ok(parsed) => fetch.resolve_txt(parsed.host_str().unwrap_or("")).await,
            Err(error) => Err(format!("解析 txt URL 失败: {error}")),
        },
        "srv" => match reqwest::Url::parse(url) {
            Ok(parsed) => fetch.resolve_srv(parsed.host_str().unwrap_or("")).await,
            Err(error) => Err(format!("解析 srv URL 失败: {error}")),
        },
        "http" | "https" => fetch.resolve_http(url).await,
        _ => Ok(Vec::new()),
    };

    let candidates = match candidates {
        Ok(candidates) if !candidates.is_empty() => candidates,
        Ok(_) => {
            log::warn!("发现协议未解析出端点，写回原 URL: {original}");
            push_original(original, state);
            return;
        }
        Err(error) => {
            log::warn!("发现协议解析失败（{error}），写回原 URL: {original}");
            push_original(original, state);
            return;
        }
    };

    for candidate in candidates {
        let candidate = candidate.trim().to_owned();
        let Some(candidate_scheme) = scheme_of(&candidate) else {
            continue;
        };
        if is_discovery_scheme(&candidate_scheme) {
            // 递归展开发现协议；超限/失败由内层处理（写回内层 original）。
            Box::pin(expand_one(&candidate, &candidate, depth + 1, fetch, state)).await;
            continue;
        }

        if super::node::validate_peer_uri(&candidate).is_none() {
            continue;
        }
        if state.expanded.len() >= MAX_DISCOVERED_PEERS {
            // 加入该端点会超过上限：停止展开该发现域，写回触发超限的发现 URL。
            log::warn!("展开端点数达到上限 {MAX_DISCOVERED_PEERS}，写回原 URL: {original}");
            push_original(original, state);
            return;
        }
        if state.seen.insert(candidate.clone()) {
            state.expanded.push(candidate);
        }
    }
}

/// 把发现 URL 写回结果（仅当它还没在结果里时）。
fn push_original(original: &str, state: &mut ExpandState) {
    if state.seen.insert(original.to_owned()) {
        state.expanded.push(original.to_owned());
    }
}

/// 解析 HTTP 2xx 响应体：每行一个候选 URL（照 EasyTier `resolve_http_body`）。
pub(crate) fn parse_http_body(body: &str) -> Vec<String> {
    body.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter_map(|line| {
            reqwest::Url::parse(line).ok()?;
            Some(line.to_owned())
        })
        .collect()
}

/// 解析 HTTP 3xx 跳转：相对 Location 用 base.join；query 内嵌 URL 也作为候选。
pub(crate) fn parse_http_redirect(base: &str, location: &str) -> Vec<String> {
    let Ok(base_url) = reqwest::Url::parse(base) else {
        return Vec::new();
    };
    let Ok(joined) = base_url.join(location) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // query 里内嵌的 connector URL（EasyTier 的 RedirectQuery）。
    for (_, value) in joined.query_pairs() {
        if reqwest::Url::parse(&value).is_ok() {
            out.push(value.into_owned());
        }
    }
    // 非 http(s)/发现协议的 Location 本身就是一个具体端点（如 tcp://、ws://）。
    if !is_discovery_scheme(joined.scheme()) {
        out.push(joined.to_string());
        return out;
    }
    // 拼接形式 http(s)://<connector-url>。
    let prefix = format!("{}://", joined.scheme());
    if let Some(rest) = location.strip_prefix(&prefix) {
        if reqwest::Url::parse(rest).is_ok() {
            out.push(rest.to_owned());
        }
    }
    // 普通 http(s) 跳转：作为下一跳交给递归展开。
    out.push(joined.to_string());
    out
}

#[cfg(test)]
mod tests;
