use std::collections::HashMap;

use async_trait::async_trait;

use super::{expand_discovery_peers, DiscoveryFetch, MAX_DISCOVERED_PEERS};

struct FakeFetch {
    txt: HashMap<String, Vec<String>>,
    srv: HashMap<String, Vec<String>>,
    http: HashMap<String, Vec<String>>,
    fail_txt: Vec<String>,
    calls: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl FakeFetch {
    fn new() -> Self {
        Self {
            txt: HashMap::new(),
            srv: HashMap::new(),
            http: HashMap::new(),
            fail_txt: Vec::new(),
            calls: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
        }
    }

    fn txt(mut self, domain: &str, urls: &[&str]) -> Self {
        self.txt.insert(
            domain.to_owned(),
            urls.iter().map(|s| s.to_string()).collect(),
        );
        self
    }

    fn http(mut self, url: &str, urls: &[&str]) -> Self {
        self.http
            .insert(url.to_owned(), urls.iter().map(|s| s.to_string()).collect());
        self
    }

    fn fail_txt(mut self, domain: &str) -> Self {
        self.fail_txt.push(domain.to_owned());
        self
    }
}

#[async_trait]
impl DiscoveryFetch for FakeFetch {
    async fn resolve_txt(&self, domain: &str) -> Result<Vec<String>, String> {
        self.calls.lock().unwrap().push(format!("txt://{domain}"));
        if self.fail_txt.iter().any(|d| d == domain) {
            return Err("boom".to_owned());
        }
        Ok(self.txt.get(domain).cloned().unwrap_or_default())
    }

    async fn resolve_srv(&self, domain: &str) -> Result<Vec<String>, String> {
        self.calls.lock().unwrap().push(format!("srv://{domain}"));
        Ok(self.srv.get(domain).cloned().unwrap_or_default())
    }

    async fn resolve_http(&self, url: &str) -> Result<Vec<String>, String> {
        self.calls.lock().unwrap().push(url.to_owned());
        Ok(self.http.get(url).cloned().unwrap_or_default())
    }
}

fn endpoints(list: &[String]) -> Vec<&str> {
    list.iter()
        .filter(|s| !s.starts_with("txt://"))
        .map(String::as_str)
        .collect()
}

#[tokio::test]
async fn txt_expands_all_candidates_and_dedupes() {
    let fetch = FakeFetch::new().txt(
        "d.example",
        &[
            "tcp://1.1.1.1:11010",
            "udp://1.1.1.1:11010",
            "tcp://1.1.1.1:11010", // 重复
            "bad-url-no-scheme",
        ],
    );
    let out = expand_discovery_peers(&["txt://d.example".to_owned()], &fetch).await;
    assert_eq!(out, vec!["tcp://1.1.1.1:11010", "udp://1.1.1.1:11010"]);
}

#[tokio::test]
async fn recursive_txt_http_txt_expands() {
    let fetch = FakeFetch::new()
        .txt("a.example", &["http://h.example/list"])
        .http("http://h.example/list", &["txt://b.example"])
        .txt("b.example", &["quic://2.2.2.2:11010"]);
    let out = expand_discovery_peers(&["txt://a.example".to_owned()], &fetch).await;
    assert_eq!(out, vec!["quic://2.2.2.2:11010"]);
}

#[tokio::test]
async fn cycle_is_broken_without_repeat_request() {
    let fetch = FakeFetch::new().txt("a.example", &["txt://a.example"]);
    let out = expand_discovery_peers(&["txt://a.example".to_owned()], &fetch).await;
    // 展开不出任何端点，写回最外层原始 URL；且只请求一次。
    assert_eq!(out, vec!["txt://a.example"]);
    let calls = fetch.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
}

#[tokio::test]
async fn exceeding_depth_writes_back_original() {
    // 链：txt://a → txt://b → txt://c → txt://d → tcp://... （超过深度 3）。
    let fetch = FakeFetch::new()
        .txt("a.example", &["txt://b.example"])
        .txt("b.example", &["txt://c.example"])
        .txt("c.example", &["txt://d.example"])
        .txt("d.example", &["tcp://3.3.3.3:11010"]);
    let out = expand_discovery_peers(&["txt://a.example".to_owned()], &fetch).await;
    // 深度 3 处（d）写回它自己的原始 URL，因为它是被递归到的那一层。
    assert!(out.contains(&"txt://d.example".to_owned()));
    assert!(!out.contains(&"tcp://3.3.3.3:11010".to_owned()));
}

#[tokio::test]
async fn exceeding_cap_keeps_first_ten_and_writes_back_original() {
    let urls: Vec<String> = (1..=15)
        .map(|i| format!("tcp://10.0.0.{i}:11010"))
        .collect();
    let url_refs: Vec<&str> = urls.iter().map(String::as_str).collect();
    let fetch = FakeFetch::new().txt("big.example", &url_refs);
    let out = expand_discovery_peers(&["txt://big.example".to_owned()], &fetch).await;
    assert_eq!(endpoints(&out).len(), MAX_DISCOVERED_PEERS);
    assert!(out.contains(&"txt://big.example".to_owned()));
}

#[tokio::test]
async fn fetch_failure_writes_back_original() {
    let fetch = FakeFetch::new().fail_txt("down.example");
    let out = expand_discovery_peers(&["txt://down.example".to_owned()], &fetch).await;
    assert_eq!(out, vec!["txt://down.example"]);
}

#[tokio::test]
async fn fixed_endpoints_are_kept_and_deduped() {
    let fetch = FakeFetch::new();
    let out = expand_discovery_peers(
        &[
            "tcp://1.1.1.1:11010".to_owned(),
            "tcp://1.1.1.1:11010".to_owned(),
            "udp://1.1.1.1:11010".to_owned(),
            "ftp://bad".to_owned(),
        ],
        &fetch,
    )
    .await;
    assert_eq!(out, vec!["tcp://1.1.1.1:11010", "udp://1.1.1.1:11010"]);
}

#[test]
fn http_body_and_redirect_parsing() {
    assert_eq!(
        super::parse_http_body("tcp://1.1.1.1:11010\n\n  udp://1.1.1.1:11010  \n"),
        vec!["tcp://1.1.1.1:11010", "udp://1.1.1.1:11010"]
    );
    let redirect = super::parse_http_redirect("http://h.example/list", "txt://b.example");
    assert_eq!(redirect, vec!["txt://b.example"]);
    let with_query =
        super::parse_http_redirect("http://h.example/r", "http://x.example/?u=tcp://2.2.2.2:1");
    assert!(with_query.iter().any(|s| s == "tcp://2.2.2.2:1"));
}
