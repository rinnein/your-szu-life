//! 生产发现数据源：DNS TXT/SRV 用 hickory，HTTP(S) 用 netproxy 的 reqwest。

use std::time::Duration;

use async_trait::async_trait;
use hickory_resolver::{
    config::{ResolverConfig, ResolverOpts},
    name_server::TokioConnectionProvider,
    system_conf::read_system_conf,
    TokioResolver,
};

use super::{DiscoveryFetch, DISCOVERY_TIMEOUT};

pub(crate) struct HickoryHttpFetch {
    resolver: TokioResolver,
    http_timeout: Duration,
}

impl Default for HickoryHttpFetch {
    fn default() -> Self {
        Self::new()
    }
}

impl HickoryHttpFetch {
    pub(crate) fn new() -> Self {
        let (config, opts): (ResolverConfig, ResolverOpts) = read_system_conf()
            .map(|(config, opts)| (config, opts))
            .unwrap_or_default();
        let resolver =
            TokioResolver::builder_with_config(config, TokioConnectionProvider::default())
                .with_options(opts)
                .build();
        Self {
            resolver,
            http_timeout: DISCOVERY_TIMEOUT,
        }
    }

    fn all_urls(data: &str) -> Vec<String> {
        data.split_whitespace()
            .filter_map(|token| {
                let url = reqwest::Url::parse(token).ok()?;
                super::super::node::validate_peer_uri(token)?;
                Some(url.to_string())
            })
            .collect()
    }
}

#[async_trait]
impl DiscoveryFetch for HickoryHttpFetch {
    async fn resolve_txt(&self, domain: &str) -> Result<Vec<String>, String> {
        let lookup = tokio::time::timeout(self.http_timeout, self.resolver.txt_lookup(domain))
            .await
            .map_err(|_| format!("TXT 查询超时: {domain}"))?
            .map_err(|error| format!("TXT 查询失败 {domain}: {error}"))?;
        let mut out = Vec::new();
        for record in lookup.iter() {
            for data in record.txt_data() {
                out.extend(Self::all_urls(&String::from_utf8_lossy(data)));
            }
        }
        Ok(out)
    }

    async fn resolve_srv(&self, domain: &str) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for proto in ["tcp", "udp"] {
            let name = format!("_easytier._{proto}.{domain}");
            let lookup = tokio::time::timeout(self.http_timeout, self.resolver.srv_lookup(&name))
                .await
                .map_err(|_| format!("SRV 查询超时: {name}"))?
                .map_err(|error| format!("SRV 查询失败 {name}: {error}"))?;
            for record in lookup.iter() {
                if record.port() == 0 {
                    continue;
                }
                let target = record.target().to_string();
                let target = target.trim_end_matches('.');
                let url = format!("{proto}://{target}:{}", record.port());
                if super::super::node::validate_peer_uri(&url).is_some() {
                    out.push(url);
                }
            }
        }
        Ok(out)
    }

    async fn resolve_http(&self, url: &str) -> Result<Vec<String>, String> {
        let client = szu_core::netproxy::client_builder()
            .build()
            .map_err(|error| format!("构建 HTTP 客户端失败: {error}"))?;
        let response = tokio::time::timeout(
            self.http_timeout,
            client
                .get(url)
                .header("X-Network-Name", "your-szu-life:public:init")
                .send(),
        )
        .await
        .map_err(|_| format!("HTTP 发现超时: {url}"))?
        .map_err(|error| format!("HTTP 发现失败 {url}: {error}"))?;

        let status = response.status().as_u16();
        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let body = response
            .text()
            .await
            .map_err(|error| format!("读取 HTTP 发现响应失败 {url}: {error}"))?;

        match status {
            200..=299 => Ok(super::parse_http_body(&body)),
            300..=399 => {
                let location = location.ok_or_else(|| "HTTP 跳转缺少 Location".to_string())?;
                Ok(super::parse_http_redirect(url, &location))
            }
            status => Err(format!("HTTP 发现返回异常状态码 {status}: {url}")),
        }
    }
}
