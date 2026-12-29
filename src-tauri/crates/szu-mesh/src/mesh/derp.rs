//! DERP map 连接组展开与延迟选点。
//!
//! `easytier-peers.json` 的 `derpMapGroups` 是 DERP map 源 URL 数组。每组独立拉取并
//! 展开全部可用节点（不走普通初始 peer 的发现展开上限/深度规则），汇总成候选池后
//! 按 Tailscale 官方 netcheck 的增量思路测速：启动时先做一次全量探测；之后常规轮次
//! 只复测当前选点与少量最快候选，全量重扫按活跃档低频执行（设置同步页打开 30 分钟、
//! 前台 2 小时、后台 6 小时），并随 `activity` 三档调整常规间隔（5 分钟 / 15 分钟 /
//! 60 分钟），当前选点失效时立即全量找替补。只把延迟最低的前 3 个节点作为 `derp://`
//! peer 加入各实例，并在选点变化时热更新所有运行中实例（不重启实例、不改网络身份
//! 与密钥）。
//!
//! 延迟探测优先请求 DERP 的 `/derp/latency-check`（GET，期望 2xx），与 Tailscale 一致；
//! 不支持该端点的兼容中继回退为 TCP 建连耗时。测速走直连路径（不走应用代理），与
//! EasyTier 自己拨号 DERP 的路径一致。切换节点沿用 Tailscale 的防抖规则：旧节点仍
//! 可达时，只有新节点快至少 10ms 且延迟不超过旧节点的 2/3 才替换。

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use reqwest::Url;

use super::node::{preset_derp_map_groups, validate_peer_uri};

/// 延迟最佳值保留窗口（与 Tailscale 的 netcheck 历史窗口一致）。
const REPORT_RETENTION: Duration = Duration::from_secs(5 * 60 + 5);
/// 常规轮询间隔：只复测当前选点与少量最快候选，避免后台反复全量扫描。
const PROBE_INTERVAL_ACTIVE: Duration = Duration::from_secs(5 * 60);
const PROBE_INTERVAL_FOREGROUND: Duration = Duration::from_secs(15 * 60);
const PROBE_INTERVAL_BACKGROUND: Duration = Duration::from_secs(60 * 60);
/// 全量重扫间隔：重新展开全部候选的延迟，低频执行以控制耗电。
const FULL_SCAN_INTERVAL_ACTIVE: Duration = Duration::from_secs(30 * 60);
const FULL_SCAN_INTERVAL_FOREGROUND: Duration = Duration::from_secs(2 * 60 * 60);
const FULL_SCAN_INTERVAL_BACKGROUND: Duration = Duration::from_secs(6 * 60 * 60);
/// 常规轮次额外复测的最快候选数量（对应 Tailscale incremental 探测最快 3 个区域）。
const INCREMENTAL_CHALLENGERS: usize = 3;
/// 分块睡眠上限：让前后台切换最多在一个小块后生效，而不是等完整个后台间隔。
const SLEEP_CHUNK: Duration = Duration::from_secs(60);
/// 单次探测超时（Tailscale `ReportTimeout`）。
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
/// 回退 TCP 建连探测的超时。
const TCP_FALLBACK_TIMEOUT: Duration = Duration::from_secs(3);
/// 并发探测上限，避免一次打开过多连接。
const PROBE_CONCURRENCY: usize = 16;
/// 加入 peers 的最低延迟节点数量（Tailscale `enoughRegions` / `numIncrementalRegions` = 3）。
const SELECTED_PEER_LIMIT: usize = 3;
/// 替换旧节点所需的最小绝对延迟差（Tailscale `preferredDERPAbsoluteDiff`）。
const SWITCH_ABSOLUTE_DIFF: Duration = Duration::from_millis(10);
/// DERP map 拉取超时与大小上限（与 EasyTier 的 `derp_map` 导入一致）。
const DERP_MAP_TIMEOUT: Duration = Duration::from_secs(5);
const DERP_MAP_MAX_BYTES: usize = 1024 * 1024;

#[derive(serde::Deserialize)]
struct DerpMapFile {
    #[serde(rename = "Regions")]
    regions: std::collections::BTreeMap<u32, DerpRegion>,
}

#[derive(serde::Deserialize)]
struct DerpRegion {
    #[serde(rename = "RegionID")]
    id: u32,
    #[serde(rename = "Nodes", default)]
    nodes: Vec<DerpNode>,
}

#[derive(serde::Deserialize)]
struct DerpNode {
    #[serde(rename = "RegionID")]
    id: u32,
    #[serde(rename = "HostName")]
    host: String,
    #[serde(rename = "DERPPort", default)]
    port: u16,
    #[serde(rename = "STUNOnly", default)]
    stun_only: bool,
    #[serde(rename = "InsecureForTests", default)]
    insecure: bool,
}

/// 解析 DERP map JSON 为 `derp://` 对端（校验规则与 EasyTier `derp_map` 导入一致：
/// 跳过 STUNOnly、拒绝 InsecureForTests、端口缺省 443，并限制 region/node 数量与
/// 主机名格式）。
fn parse_derp_map(json: &str) -> Result<Vec<String>, String> {
    let map: DerpMapFile =
        serde_json::from_str(json).map_err(|error| format!("DERP map 不是合法 JSON: {error}"))?;
    if map.regions.len() > 256 {
        return Err("DERP map region 数量超过 256".into());
    }
    let mut peers = Vec::new();
    for (id, region) in map.regions {
        if id == 0 || id != region.id || region.nodes.len() > 32 {
            return Err("DERP map 包含无效的 region".into());
        }
        for node in region.nodes {
            if node.stun_only {
                continue;
            }
            if node.id != id || node.insecure {
                return Err("DERP map 包含无效的节点".into());
            }
            let valid_host = node.host.len() <= 253
                && node.host.split('.').all(|part| {
                    !part.is_empty()
                        && part.len() <= 63
                        && !part.starts_with('-')
                        && !part.ends_with('-')
                        && part
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                });
            if !valid_host {
                return Err(format!("DERP map 节点主机名无效: {}", node.host));
            }
            let port = if node.port == 0 { 443 } else { node.port };
            peers.push(format!("derp://{}:{port}", node.host));
        }
    }
    if peers.is_empty() {
        return Err("DERP map 中没有可用节点".into());
    }
    Ok(peers)
}

async fn fetch_derp_map(source: &str) -> Result<Vec<String>, String> {
    let source = source.trim();
    if source.starts_with('{') {
        return parse_derp_map(source);
    }
    let url = Url::parse(source).map_err(|error| format!("DERP map 地址无效: {error}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(format!("DERP map 只支持 HTTP(S) 地址: {source}"));
    }
    let client = szu_core::netproxy::client_builder()
        .build()
        .map_err(|error| format!("构建 HTTP 客户端失败: {error}"))?;
    let response = tokio::time::timeout(DERP_MAP_TIMEOUT, client.get(url).send())
        .await
        .map_err(|_| format!("拉取 DERP map 超时: {source}"))?
        .map_err(|error| format!("拉取 DERP map 失败 {source}: {error}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "拉取 DERP map 失败 {source}: HTTP {}",
            response.status()
        ));
    }
    let bytes = tokio::time::timeout(DERP_MAP_TIMEOUT, response.bytes())
        .await
        .map_err(|_| format!("读取 DERP map 超时: {source}"))?
        .map_err(|error| format!("读取 DERP map 失败 {source}: {error}"))?;
    if bytes.len() > DERP_MAP_MAX_BYTES {
        return Err(format!(
            "DERP map 超过 {DERP_MAP_MAX_BYTES} 字节上限: {source}"
        ));
    }
    let json = std::str::from_utf8(&bytes).map_err(|_| "DERP map 不是有效 UTF-8".to_string())?;
    parse_derp_map(json.trim())
}

/// 展开全部 DERP map 连接组：每组全部节点合并去重，不受普通 peer 展开的 10 个上限约束。
async fn expand_groups(groups: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut peers = Vec::new();
    for group in groups {
        match fetch_derp_map(group).await {
            Ok(nodes) => {
                let total = nodes.len();
                let before = peers.len();
                for node in nodes {
                    if validate_peer_uri(&node).is_some() && seen.insert(node.clone()) {
                        peers.push(node);
                    }
                }
                log::info!(
                    "DERP map 连接组 {group} 展开 {total} 个可用节点（去重新增 {} 个）",
                    peers.len() - before
                );
            }
            Err(error) => {
                log::warn!("DERP map 连接组 {group} 未展开: {error}");
            }
        }
    }
    peers
}

struct PeerSample {
    /// 保留窗口内见过的最低延迟，抑制单次抖动。
    best: Duration,
    /// 最近一次成功探测时间；过期样本会被清理。
    last_ok: Instant,
}

struct SelectionState {
    selected: Vec<String>,
    /// 当前认为可达的候选节点及其最佳延迟（只覆盖全量/增量轮次测过的节点）。
    samples: HashMap<String, PeerSample>,
    last_full_scan: Option<Instant>,
}

static STATE: OnceLock<Mutex<SelectionState>> = OnceLock::new();

fn state() -> &'static Mutex<SelectionState> {
    STATE.get_or_init(|| {
        Mutex::new(SelectionState {
            selected: Vec::new(),
            samples: HashMap::new(),
            last_full_scan: None,
        })
    })
}

fn probe_interval(tier: szu_core::activity::ActivityTier) -> Duration {
    use szu_core::activity::ActivityTier;
    match tier {
        ActivityTier::Active => PROBE_INTERVAL_ACTIVE,
        ActivityTier::Foreground => PROBE_INTERVAL_FOREGROUND,
        ActivityTier::Background => PROBE_INTERVAL_BACKGROUND,
    }
}

fn full_scan_interval(tier: szu_core::activity::ActivityTier) -> Duration {
    use szu_core::activity::ActivityTier;
    match tier {
        ActivityTier::Active => FULL_SCAN_INTERVAL_ACTIVE,
        ActivityTier::Foreground => FULL_SCAN_INTERVAL_FOREGROUND,
        ActivityTier::Background => FULL_SCAN_INTERVAL_BACKGROUND,
    }
}

/// 当前选出的最低延迟 DERP peers（供新实例启动时直接使用）。
pub(crate) fn selected_peers() -> Vec<String> {
    state()
        .lock()
        .map(|state| state.selected.clone())
        .unwrap_or_default()
}

/// 启动后台 DERP 选点任务；进程内只启动一次。
pub(crate) fn ensure_started() {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.get().is_some() {
        return;
    }
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    if STARTED.set(()).is_err() {
        return;
    }
    handle.spawn(async move {
        monitor().await;
    });
}

async fn monitor() {
    let groups = preset_derp_map_groups();
    if groups.is_empty() {
        return;
    }
    let mut candidates = expand_groups(&groups).await;
    while candidates.is_empty() {
        log::warn!("所有 DERP map 连接组都未展开出可用节点，稍后重试");
        tokio::time::sleep(PROBE_INTERVAL_BACKGROUND).await;
        candidates = expand_groups(&groups).await;
    }
    loop {
        let tier = szu_core::activity::tier(Some("mesh"));
        let (probe_set, is_full) = next_probe_set(&candidates, tier);
        let report = probe_candidates(&probe_set).await;
        let selected_failed =
            apply_report(&candidates, &report, &probe_set, is_full).await;
        if !is_full && selected_failed {
            // 当前选点失效时立刻全量重扫找替补，避免等下一个全量周期。
            let full_set = candidates.clone();
            let report = probe_candidates(&full_set).await;
            apply_report(&candidates, &report, &full_set, true).await;
        }
        sleep_until_next_probe().await;
    }
}

/// 决定本轮探测集合：到期则全量；否则只测当前选点与少量最快候选。
fn next_probe_set(
    candidates: &[String],
    tier: szu_core::activity::ActivityTier,
) -> (Vec<String>, bool) {
    let Ok(state) = state().lock() else {
        return (candidates.to_vec(), true);
    };
    let full_due = state
        .last_full_scan
        .map_or(true, |at| at.elapsed() >= full_scan_interval(tier));
    if full_due || state.selected.is_empty() {
        return (candidates.to_vec(), true);
    }
    let set = incremental_probe_set(candidates, &state.selected, &state.samples);
    if set.is_empty() {
        return (candidates.to_vec(), true);
    }
    (set, false)
}

fn incremental_probe_set(
    candidates: &[String],
    selected: &[String],
    samples: &HashMap<String, PeerSample>,
) -> Vec<String> {
    let mut set: Vec<String> = selected.to_vec();
    let mut challengers: Vec<(Duration, String)> = candidates
        .iter()
        .filter(|peer| !selected.contains(peer))
        .filter_map(|peer| samples.get(peer).map(|sample| (sample.best, peer.clone())))
        .collect();
    challengers.sort();
    for (_, peer) in challengers.into_iter().take(INCREMENTAL_CHALLENGERS) {
        if !set.contains(&peer) {
            set.push(peer);
        }
    }
    set
}

async fn sleep_until_next_probe() {
    let start = Instant::now();
    loop {
        let interval = probe_interval(szu_core::activity::tier(Some("mesh")));
        let elapsed = start.elapsed();
        if elapsed >= interval {
            return;
        }
        let remaining = interval - elapsed;
        let chunk = szu_core::activity::sleep_chunk(remaining, SLEEP_CHUNK);
        tokio::time::sleep(chunk).await;
    }
}

/// 测速全部候选节点；返回成功探测到的节点 -> 延迟（最佳尝试）。
async fn probe_candidates(candidates: &[String]) -> HashMap<String, Duration> {
    let client = match szu_core::netproxy::direct_client_builder()
        .timeout(PROBE_TIMEOUT)
        .pool_max_idle_per_host(0)
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            log::warn!("构建 DERP 延迟探测客户端失败: {error}");
            return HashMap::new();
        }
    };
    let semaphore = std::sync::Arc::new(tokio::sync::Semaphore::new(PROBE_CONCURRENCY));
    let mut tasks = Vec::with_capacity(candidates.len());
    for peer in candidates {
        let client = client.clone();
        let peer = peer.clone();
        let semaphore = semaphore.clone();
        tasks.push(tokio::spawn(async move {
            let _permit = semaphore.acquire_owned().await.ok()?;
            probe_peer(&client, &peer).await.map(|latency| (peer, latency))
        }));
    }
    let mut results = HashMap::new();
    for task in tasks {
        if let Ok(Some((peer, latency))) = task.await {
            results.insert(peer, latency);
        }
    }
    results
}

async fn probe_peer(client: &reqwest::Client, peer: &str) -> Option<Duration> {
    let url = Url::parse(peer).ok()?;
    let host = url.host_str()?;
    let port = url.port().unwrap_or(443);
    let probe_url = format!("https://{host}:{port}/derp/latency-check");
    let started = Instant::now();
    match tokio::time::timeout(PROBE_TIMEOUT, client.get(&probe_url).send()).await {
        Ok(Ok(response)) if response.status().is_success() => {
            return Some(started.elapsed());
        }
        // 超时说明目标不可达或严重拥塞，不再做回退探测。
        Err(_) => return None,
        Ok(_) => {}
    }
    let started = Instant::now();
    match tokio::time::timeout(
        TCP_FALLBACK_TIMEOUT,
        tokio::net::TcpStream::connect((host, port)),
    )
    .await
    {
        Ok(Ok(_)) => Some(started.elapsed()),
        _ => None,
    }
}

/// 新节点相对旧节点是否「明显更快」：至少快 10ms 且延迟不超过旧节点的 2/3。
fn clearly_better(new: Duration, old: Duration) -> bool {
    old.saturating_sub(new) >= SWITCH_ABSOLUTE_DIFF && new * 3 <= old * 2
}

/// 从候选池选出最低延迟的前 3 个节点；保留仍可达且没有被明显超越的旧节点。
fn select_peers(
    candidates: &[String],
    current: &[String],
    effective: &HashMap<String, Duration>,
) -> Vec<String> {
    let mut ranked: Vec<String> = candidates
        .iter()
        .filter(|peer| effective.contains_key(*peer))
        .cloned()
        .collect();
    ranked.sort_by(|a, b| {
        effective[a]
            .cmp(&effective[b])
            .then_with(|| a.cmp(b))
    });
    let mut chosen: Vec<String> = ranked
        .iter()
        .take(SELECTED_PEER_LIMIT)
        .cloned()
        .collect();
    for old in current {
        if chosen.contains(old) {
            continue;
        }
        let Some(old_latency) = effective.get(old) else {
            continue;
        };
        if chosen.len() < SELECTED_PEER_LIMIT {
            chosen.push(old.clone());
            continue;
        }
        let Some(worst) = chosen
            .iter()
            .max_by(|a, b| {
                effective
                    .get(a.as_str())
                    .cmp(&effective.get(b.as_str()))
                    .then_with(|| b.cmp(a))
            })
            .cloned()
        else {
            continue;
        };
        let worst_latency = effective.get(&worst).copied().unwrap_or(*old_latency);
        if !clearly_better(worst_latency, *old_latency) {
            chosen.retain(|peer| peer != &worst);
            chosen.push(old.clone());
        }
    }
    // 固定按 peer 字符串排序，保证同一组节点不会因延迟抖动改变顺序而触发无谓的热更新。
    chosen.sort();
    chosen
}

/// 应用一轮探测结果并更新选点；返回本轮是否有当前选中的节点探测失败。
async fn apply_report(
    candidates: &[String],
    report: &HashMap<String, Duration>,
    probed: &[String],
    is_full: bool,
) -> bool {
    let now = Instant::now();
    let (old_selected, effective, selected_failed) = {
        let Ok(mut state) = state().lock() else {
            return false;
        };
        let old_selected = state.selected.clone();
        let selected_failed = old_selected.iter().any(|peer| {
            probed.iter().any(|probed_peer| probed_peer == peer)
                && !report.contains_key(peer)
        });
        for peer in probed {
            if let Some(latency) = report.get(peer) {
                let best = match state.samples.get(peer) {
                    Some(sample) if now.duration_since(sample.last_ok) <= REPORT_RETENTION => {
                        sample.best.min(*latency)
                    }
                    _ => *latency,
                };
                state.samples.insert(
                    peer.clone(),
                    PeerSample {
                        best,
                        last_ok: now,
                    },
                );
            } else {
                state.samples.remove(peer);
            }
        }
        state
            .samples
            .retain(|_, sample| now.duration_since(sample.last_ok) <= REPORT_RETENTION);
        if is_full {
            state.last_full_scan = Some(now);
        }
        let effective: HashMap<String, Duration> = candidates
            .iter()
            .filter_map(|peer| {
                state
                    .samples
                    .get(peer)
                    .map(|sample| (peer.clone(), sample.best))
            })
            .collect();
        (old_selected, effective, selected_failed)
    };
    if effective.is_empty() {
        if report.is_empty() {
            log::warn!("本轮 DERP 测速没有任何节点可达，保留现有选点");
        }
        return selected_failed;
    }
    let selected = select_peers(candidates, &old_selected, &effective);
    if selected == old_selected {
        return selected_failed;
    }
    if let Ok(mut state) = state().lock() {
        state.selected = selected.clone();
    }
    log::info!("DERP 选点更新为 {} 个最低延迟节点: {selected:?}", selected.len());
    super::node::apply_derp_peers_to_all(&selected).await;
    selected_failed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derp_map_json_expands_to_derp_peers() {
        let json = r#"{
            "Regions": {
                "1": {
                    "RegionID": 1,
                    "Nodes": [
                        {"RegionID": 1, "HostName": "derp1.example.com"},
                        {"RegionID": 1, "HostName": "stun.example.com", "STUNOnly": true}
                    ]
                },
                "2": {
                    "RegionID": 2,
                    "Nodes": [
                        {"RegionID": 2, "HostName": "derp2.example.com", "DERPPort": 8443}
                    ]
                }
            }
        }"#;
        let peers = parse_derp_map(json).expect("DERP map 应能解析");
        assert_eq!(
            peers,
            vec![
                "derp://derp1.example.com:443".to_string(),
                "derp://derp2.example.com:8443".to_string(),
            ]
        );
    }

    #[test]
    fn incremental_probe_set_covers_selected_and_fastest_challengers() {
        let candidates: Vec<String> = ["a", "b", "c", "d", "e", "f"]
            .iter()
            .map(|name| format!("derp://{name}.example:443"))
            .collect();
        let selected = vec![candidates[0].clone()];
        let samples: HashMap<String, PeerSample> = [
            (candidates[0].clone(), Duration::from_millis(50)),
            (candidates[1].clone(), Duration::from_millis(30)),
            (candidates[2].clone(), Duration::from_millis(10)),
            (candidates[3].clone(), Duration::from_millis(20)),
            (candidates[4].clone(), Duration::from_millis(40)),
        ]
        .into_iter()
        .map(|(peer, latency)| {
            (
                peer,
                PeerSample {
                    best: latency,
                    last_ok: Instant::now(),
                },
            )
        })
        .collect();
        let set = incremental_probe_set(&candidates, &selected, &samples);
        assert_eq!(
            set,
            vec![
                candidates[0].clone(),
                candidates[2].clone(),
                candidates[3].clone(),
                candidates[1].clone(),
            ]
        );
    }

    #[test]
    fn probe_intervals_are_slower_in_background() {
        use szu_core::activity::ActivityTier;
        assert!(probe_interval(ActivityTier::Active) < probe_interval(ActivityTier::Foreground));
        assert!(probe_interval(ActivityTier::Foreground) < probe_interval(ActivityTier::Background));
        assert!(full_scan_interval(ActivityTier::Active) < full_scan_interval(ActivityTier::Background));
    }

    #[test]
    fn selects_lowest_latency_top_three() {
        let candidates: Vec<String> = ["a", "b", "c", "d"]
            .iter()
            .map(|name| format!("derp://{name}.example:443"))
            .collect();
        let effective: HashMap<String, Duration> = [
            (candidates[0].clone(), Duration::from_millis(30)),
            (candidates[1].clone(), Duration::from_millis(10)),
            (candidates[2].clone(), Duration::from_millis(20)),
            (candidates[3].clone(), Duration::from_millis(40)),
        ]
        .into_iter()
        .collect();
        let selected = select_peers(&candidates, &[], &effective);
        assert_eq!(
            selected,
            vec![candidates[0].clone(), candidates[1].clone(), candidates[2].clone()]
        );
    }

    #[test]
    fn keeps_current_peers_unless_challenger_is_clearly_faster() {
        let candidates: Vec<String> = ["a", "b", "c", "d", "e", "f"]
            .iter()
            .map(|name| format!("derp://{name}.example:443"))
            .collect();
        let current = vec![candidates[0].clone(), candidates[1].clone(), candidates[2].clone()];
        let effective: HashMap<String, Duration> = [
            (candidates[0].clone(), Duration::from_millis(20)),
            (candidates[1].clone(), Duration::from_millis(30)),
            (candidates[2].clone(), Duration::from_millis(40)),
            (candidates[3].clone(), Duration::from_millis(15)),
            (candidates[4].clone(), Duration::from_millis(16)),
            (candidates[5].clone(), Duration::from_millis(17)),
        ]
        .into_iter()
        .collect();
        let selected = select_peers(&candidates, &current, &effective);
        // a(20) 只比 d(15) 慢 5ms，按防抖规则保留；b/c 被明显更快的 d/e 替换。
        assert_eq!(
            selected,
            vec![candidates[0].clone(), candidates[3].clone(), candidates[4].clone()]
        );
    }
}
