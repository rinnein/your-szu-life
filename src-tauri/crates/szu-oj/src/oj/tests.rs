use super::*;
use szu_core::storage::testing::MemoryCredentialStore;
use szu_core::storage::CredentialStore;
use std::{
    io::{Read, Write},
    net::TcpListener,
};
fn setup() -> (tempfile::TempDir, Arc<Service>) {
    let dir = tempfile::tempdir().unwrap();
    let service = Service::new(
        None,
        Arc::new(MemoryCredentialStore::default()),
        dir.path().join("state.json"),
    )
    .unwrap();
    (dir, service)
}
fn input(url: &str) -> SiteInput {
    SiteInput {
        id: None,
        name: "测试 OJ".into(),
        url: url.into(),
        username: "student".into(),
        password: Some("fixture-password".into()),
        clear_credentials: false,
        reminders: true,
    }
}
fn fixture() -> Value {
    json!({"id":12,"group":{"id":3},"title":"练习","description":"<p>说明</p>","begin_time":"2026-10-04T00:00:00+08:00","end_time":"2026-10-05T00:00:00+08:00","now_time":"2026-10-04T12:00:00+08:00","problem_json":{"0":[{"id":1,"title":"相加","description":"<p>计算</p>","time_limit":1.5,"memory_limit":128,"sample_input":["  1 2\n"],"sample_output":["3"],"languages":{"cpp":true},"hint":"提示"}],"1":[{"id":2,"description":"选择","choice":["甲","乙"],"multiple":false}],"2":[{"id":3,"description":"[=] 和 [=]"}],"3":[{"id":4,"description":"解释"}],"4":[{"id":5,"title":"补全","languages":["py"],"code_template":{"py":"print([=])"}}]},"problem_score":{"0":{"1":20}}})
}
fn contest(id: &str, begin: i64, end: i64, now: i64) -> Contest {
    Contest {
        id: id.into(),
        group_id: "1".into(),
        title: "测验".into(),
        description: String::new(),
        begin,
        end,
        now,
        is_exam: false,
    }
}
fn read_request(stream: &mut std::net::TcpStream) -> String {
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(4)))
        .unwrap();
    let mut raw = vec![];
    let mut buffer = [0; 4096];
    loop {
        let n = stream.read(&mut buffer).unwrap();
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buffer[..n]);
        if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            let header = String::from_utf8_lossy(&raw[..end]);
            let len = header
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length: ")
                        .and_then(|v| v.parse::<usize>().ok())
                })
                .unwrap_or(0);
            if raw.len() >= end + 4 + len {
                break;
            }
        }
    }
    String::from_utf8_lossy(&raw).into_owned()
}
fn respond(stream: &mut std::net::TcpStream, status: u16, value: &Value) {
    let body = value.to_string();
    write!(
        stream,
        "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
}
// A bounded HTTP double; no test touches the user's OJ account or keyring.
fn server(responses: Vec<(u16, Value)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        let mut captured = vec![];
        for (status, value) in responses {
            let (mut stream, _) = listener.accept().unwrap();
            captured.push(read_request(&mut stream));
            respond(&mut stream, status, &value);
        }
        captured
    });
    (url, handle)
}
/// 队列耗尽后一律 404 并持续受理，便于断言「哪些路径被探测、哪些从未被探测」。
fn probing_server(responses: Vec<(u16, Value)>) -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let captured = Arc::new(std::sync::Mutex::new(vec![]));
    let inner = captured.clone();
    std::thread::spawn(move || {
        let mut queue = responses.into_iter();
        while let Ok((mut stream, _)) = listener.accept() {
            let request = read_request(&mut stream);
            inner
                .lock()
                .unwrap()
                .push(request.lines().next().unwrap_or_default().to_owned());
            let (status, value) = queue.next().unwrap_or((404, json!({})));
            respond(&mut stream, status, &value);
        }
    });
    (url, captured)
}
#[test]
fn nine_defaults_preserve_addresses_and_restrictions() {
    let rows = defaults();
    assert_eq!(rows.len(), 9);
    assert_eq!(rows[2].url, "http://172.31.221.56/");
    assert!(rows[2].name.contains("老师"));
    assert!(rows[8].name.contains("关闭学生"));
}
#[test]
fn url_validation_preserves_subpath() {
    assert_eq!(
        client::normalize("http://example.test/oj")
            .unwrap()
            .as_str(),
        "http://example.test/oj/"
    );
    for url in [
        "file:///etc/passwd",
        "https://user:pw@example.test/",
        "http://a/?x=1",
        "http://a/#x",
    ] {
        assert!(client::normalize(url).is_err())
    }
}
#[test]
fn credentials_survive_service_restart_through_encrypted_vault() {
    // 回归：OJ 账号原为单一 JSON 条目，改为加密文档后必须仍能跨重启还原账号与会话。
    // 直接驱动 vault 与文档层，不依赖全局单例。
    use szu_core::storage::{
        entries::{self, VaultDocument},
        vault::{Vault, KEY_LEN},
    };
    let dir = tempfile::tempdir().unwrap();
    let key = [11u8; KEY_LEN];
    let raw = r#"{"szu-1":{"username":"student","password":"fixture-password","url":"http://example.test/","cookies":"session=abc"}}"#;

    let vault = Vault::open(dir.path().to_path_buf(), key);
    vault
        .update(|document| entries::set_oj_raw(document, raw))
        .unwrap();

    // 重新打开，模拟应用重启。
    let reopened = Vault::open(dir.path().to_path_buf(), key);
    let loaded = entries::load_oj_accounts(&reopened).unwrap().unwrap();
    let parsed: std::collections::BTreeMap<String, super::model::Secret> =
        serde_json::from_str(&loaded).unwrap();
    assert_eq!(parsed["szu-1"].cookies, "session=abc");
    assert_eq!(parsed["szu-1"].password, "fixture-password");

    // 文档必须与设置导出共用结构：账号与会话分列两个键。
    let document: VaultDocument = reopened.document().unwrap();
    assert!(document.entries.contains_key(entries::OJ_ACCOUNTS));
    assert!(document.entries.contains_key(entries::OJ_SESSIONS));
}

#[test]
fn configuration_enables_without_network_and_never_returns_password() {
    let (_d, s) = setup();
    let id = s.save_site(input("http://example.test/")).unwrap();
    let snapshot = s.snapshot();
    assert_eq!(snapshot.sites[0].site.id, id);
    assert!(snapshot.sites[0].enabled);
    assert!(!serde_json::to_string(&snapshot)
        .unwrap()
        .contains("fixture-password"));
}
#[test]
fn changing_url_requires_password_and_cancels_old_session() {
    let (_d, s) = setup();
    let id = s.save_site(input("http://example.test/")).unwrap();
    let e = s.entry(&id).unwrap();
    let mut i = input("http://new.test/");
    i.id = Some(id.clone());
    i.password = None;
    assert!(s.save_site(i).is_err());
    let mut i = input("http://new.test/");
    i.id = Some(id.clone());
    s.save_site(i).unwrap();
    assert!(e.client.cancel.is_cancelled());
    assert_ne!(e.epoch, s.entry(&id).unwrap().epoch);
}
#[test]
fn account_changes_reject_old_drafts() {
    let (_d, s) = setup();
    let id = s.save_site(input("http://example.test/")).unwrap();
    let e = s.entry(&id).unwrap();
    let mut i = input("http://example.test/");
    i.id = Some(id.clone());
    i.username = "other".into();
    s.save_site(i).unwrap();
    assert!(s
        .save_draft(DraftInput {
            site_id: id,
            contest_id: "1".into(),
            problem_key: "0:1".into(),
            account: e.username.clone(),
            epoch: e.epoch,
            draft: Draft::default()
        })
        .is_err());
}
#[test]
fn language_drafts_restore_independently() {
    let (_d, s) = setup();
    let id = s.save_site(input("http://example.test/")).unwrap();
    let e = s.entry(&id).unwrap();
    for (language, code) in [("cpp", "int main(){}"), ("py", "print(1)")] {
        s.save_draft(DraftInput {
            site_id: id.clone(),
            contest_id: "1".into(),
            problem_key: "0:1".into(),
            account: e.username.clone(),
            epoch: e.epoch,
            draft: Draft {
                language: language.into(),
                code: code.into(),
                revision: 1,
                ..Default::default()
            },
        })
        .unwrap();
    }
    assert_eq!(
        s.draft_for_language(&id, "1", "0:1", "cpp")
            .unwrap()
            .unwrap()
            .code,
        "int main(){}"
    );
}
#[test]
fn parse_all_problem_types_without_solutions() {
    let raw = fixture();
    let p = protocol::problems(&raw).unwrap();
    assert_eq!(p.len(), 5);
    assert_eq!(p[0].time_limit, 1.5);
    assert_eq!(p[2].blanks, 2);
    assert!(!p[1].multiple);
    assert_eq!(p[4].templates["py"], "print([=])");
}
#[test]
fn malformed_samples_fail_instead_of_silently_dropping() {
    let mut raw = fixture();
    raw["problem_json"]["0"][0]["sample_output"] = json!([]);
    assert!(protocol::problems(&raw).is_err());
}
#[test]
fn companion_converts_seconds_and_preserves_whitespace() {
    let raw = fixture();
    let c = protocol::contest(&raw).unwrap();
    let p = protocol::problems(&raw).unwrap();
    let result = protocol::companion(&defaults()[0], &c, &p[0], "batch", 2, true).unwrap();
    assert_eq!(result["timeLimit"], 1500);
    assert_eq!(result["tests"][0]["input"], "  1 2\n");
    assert_eq!(result["tests"][0]["output"], "3\n");
    assert_eq!(result["batch"]["size"], 2);
}
#[test]
fn noncode_answers_use_szu_contract() {
    let p = protocol::problems(&fixture()).unwrap();
    let drafts = BTreeMap::from([
        (
            "1:2".into(),
            Draft {
                answer: json!([1]),
                ..Default::default()
            },
        ),
        (
            "2:3".into(),
            Draft {
                answer: json!(["a", "b"]),
                ..Default::default()
            },
        ),
        (
            "3:4".into(),
            Draft {
                answer: json!("解释"),
                ..Default::default()
            },
        ),
    ]);
    let body = protocol::noncode_body("12", &p, &drafts).unwrap();
    assert_eq!(body["choice_submission"]["2"], json!([1]));
    assert_eq!(body["qa_submission_list"][0]["qa_problem_id"], 4);
    assert!(body.get("code").is_none());
}
#[test]
fn initial_baseline_does_not_notify_old_contests() {
    let mut known = Known::default();
    assert!(monitor::changes(&mut known, &[contest("1", 100, 9_000_000, 0)], 0).is_empty());
    assert!(known.initialized);
}
#[test]
fn new_start_events_are_deduplicated() {
    let mut known = Known::default();
    monitor::changes(&mut known, &[contest("1", 100, 4_000_000, 0)], 0);
    assert_eq!(
        monitor::changes(&mut known, &[contest("1", 100, 4_000_000, 100)], 100).len(),
        1
    );
    assert!(monitor::changes(&mut known, &[contest("1", 100, 4_000_000, 200)], 200).is_empty());
    assert!(monitor::changes(
        &mut known,
        &[contest("1", 100, 4_000_000, 500_000)],
        500_000
    )
    .is_empty());
    assert!(monitor::changes(
        &mut known,
        &[contest("1", 100, 4_000_000, 600_000)],
        600_000
    )
    .is_empty());
    assert!(monitor::changes(
        &mut known,
        &[contest("1", 100, 4_100_000, 600_000)],
        600_000
    )
    .is_empty());
}
#[test]
fn identifiers_are_scoped_by_site_and_account() {
    assert_ne!(scope("a", "user"), scope("b", "user"));
    assert_ne!(scope("a", "user"), scope("a", "other"));
}
#[test]
fn persistence_keeps_reminder_state() {
    let (_d, s) = setup();
    {
        let mut r = s.runtime.lock().unwrap();
        let k = r.data.known.entry(scope("szu-67", "student")).or_default();
        monitor::changes(k, &[contest("base", 0, 2000, 1000)], 1000);
        monitor::changes(
            k,
            &[
                contest("base", 0, 2000, 1000),
                contest("new", 0, 2000, 1000),
            ],
            1000,
        );
        s.persist(&r).unwrap();
    }
    let data = persistence::read(&s.path).unwrap();
    assert_eq!(data.known[&scope("szu-67", "student")].events.len(), 1);
}
#[tokio::test]
async fn paginated_list_uses_all_pages() {
    let (url, handle) = server(vec![
        (200, json!({"count":2,"results":[{"id":1}]})),
        (200, json!({"count":2,"results":[{"id":2}]})),
    ]);
    let client = Client::new(&url, "").unwrap();
    assert_eq!(client.list("groups/", &[]).await.unwrap().len(), 2);
    let requests = handle.join().unwrap();
    assert!(requests[1].contains("offset=1"));
}
#[tokio::test]
async fn incomplete_pagination_is_an_error() {
    let (url, handle) = server(vec![
        (200, json!({"count":2,"results":[{"id":1}]})),
        (200, json!({"count":2,"results":[]})),
    ]);
    assert!(Client::new(&url, "")
        .unwrap()
        .list("groups/", &[])
        .await
        .is_err());
    handle.join().unwrap();
}
#[tokio::test]
async fn forbidden_is_not_session_expiry() {
    let (url, handle) = server(vec![(403, json!({}))]);
    let error = Client::new(&url, "")
        .unwrap()
        .get("groups/", &[])
        .await
        .unwrap_err();
    assert_eq!(error.status, Some(403));
    assert!(!error.uncertain);
    handle.join().unwrap();
}
#[tokio::test]
async fn login_failure_includes_bounded_raw_response() {
    let (url, handle) = server(vec![(403, json!({"detail":"账号被拒绝","trace":"fixture"}))]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    e.state.lock().unwrap().captcha = Some(("token".into(), "server-key".into(), "image".into()));
    let error = s
        .login(&id, &e, Some(("token".into(), "ABCD".into())))
        .await
        .unwrap_err();
    assert!(error.contains("HTTP 403"));
    assert!(error.contains("账号被拒绝"));
    assert!(error.contains("原始响应"));
    assert_eq!(handle.join().unwrap().len(), 1);
    assert_eq!(e.state.lock().unwrap().session, Session::CaptchaRequired);
    s.scan(true).await;
    let state = e.state.lock().unwrap();
    assert_eq!(state.session, Session::CaptchaRequired);
    assert!(state.captcha.is_none());
}
#[tokio::test]
async fn failing_post_is_not_retried() {
    let (url, handle) = server(vec![(503, json!({}))]);
    let error = Client::new(&url, "")
        .unwrap()
        .request(
            reqwest::Method::POST,
            "code-submission/",
            &[],
            Some(&json!({"code":"x"})),
        )
        .await
        .unwrap_err();
    assert!(error.uncertain);
    assert_eq!(handle.join().unwrap().len(), 1);
}
#[tokio::test]
async fn cancelled_account_cannot_send() {
    let client = Client::new("http://127.0.0.1:1/", "").unwrap();
    client.cancel.cancel();
    assert!(client
        .get("groups/", &[])
        .await
        .unwrap_err()
        .message
        .contains("变化"));
}
#[test]
fn ocr_recognize_runs_model() {
    match ocr::recognize(include_bytes!("fixtures/captcha.png")) {
        Ok(output) => assert_eq!(output.to_uppercase(), "HIUZ"),
        Err(err) => assert_eq!(err, "ocr_missing"),
    }
}
#[tokio::test]
async fn uncertain_submission_is_persisted_and_cannot_repeat() {
    let mut raw = fixture();
    raw["problem_json"] = json!({"0":raw["problem_json"]["0"].clone()});
    let (url, handle) = server(vec![
        (200, raw),
        (200, json!({"count":0,"results":[]})),
        (503, json!({})),
    ]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    e.state.lock().unwrap().session = Session::Ready;
    s.save_draft(DraftInput {
        site_id: id.clone(),
        account: e.username.clone(),
        epoch: e.epoch,
        contest_id: "12".into(),
        problem_key: "0:1".into(),
        draft: Draft {
            language: "cpp".into(),
            code: "int main(){}".into(),
            revision: 1,
            ..Default::default()
        },
    })
    .unwrap();
    let request = || SubmitInput {
        site_id: id.clone(),
        account: e.username.clone(),
        epoch: e.epoch,
        contest_id: "12".into(),
        problem_key: Some("0:1".into()),
    };
    assert!(s.submit(request()).await.is_err());
    assert_eq!(persistence::read(&s.path).unwrap().uncertain.len(), 1);
    assert!(s.submit(request()).await.unwrap_err().contains("待确认"));
    let requests = handle.join().unwrap();
    assert_eq!(requests.len(), 3);
    assert!(requests[2].starts_with("POST /api/code-submission/"));
}
#[tokio::test]
async fn manual_captcha_keeps_credentials_native_and_uses_csrf() {
    let (url, handle) = server(vec![
        (200, json!({"id":9})),
        (200, json!({"id":9,"username":"student"})),
    ]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    e.client
        .jar
        .lock()
        .unwrap()
        .parse("csrftoken=fixture-csrf; Path=/", &e.client.base)
        .unwrap();
    e.state.lock().unwrap().captcha = Some(("token".into(), "server-key".into(), "image".into()));
    s.login(&id, &e, Some(("token".into(), "ABCD".into())))
        .await
        .unwrap();
    assert_eq!(e.state.lock().unwrap().session, Session::Ready);
    let requests = handle.join().unwrap();
    assert!(requests[0]
        .to_ascii_lowercase()
        .contains("x-csrftoken: fixture-csrf"));
    assert!(requests[0].contains("\"captcha_key\":\"server-key\""));
    assert!(!serde_json::to_string(&s.snapshot())
        .unwrap()
        .contains("fixture-password"));
}
#[tokio::test]
async fn companion_sender_posts_complete_batch_without_oj_cookies() {
    let mut raw = fixture();
    let first = raw["problem_json"]["0"][0].clone();
    let mut second = first.clone();
    second["id"] = json!(8);
    raw["problem_json"] = json!({"0":[first,second]});
    let (url, origin) = server(vec![(200, raw), (200, json!({"count":0,"results":[]}))]);
    let (receiver, received) = server(vec![(200, json!({})), (200, json!({}))]);
    let port = reqwest::Url::parse(&receiver).unwrap().port().unwrap();
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    e.state.lock().unwrap().session = Session::Ready;
    e.client
        .jar
        .lock()
        .unwrap()
        .parse("sessionid=private-fixture; Path=/", &e.client.base)
        .unwrap();
    let response = s.send_companion(&id, "12", vec![], port).await.unwrap();
    assert_eq!(response["sent"], 2);
    origin.join().unwrap();
    let requests = received.join().unwrap();
    let values: Vec<Value> = requests
        .iter()
        .map(|r| serde_json::from_str(r.split_once("\r\n\r\n").unwrap().1).unwrap())
        .collect();
    for request in &requests {
        assert!(request.starts_with("POST / HTTP/1.1"));
        assert!(!request.to_ascii_lowercase().contains("cookie:"));
    }
    assert_eq!(values[0]["batch"]["id"], values[1]["batch"]["id"]);
    assert_eq!(values[0]["batch"]["size"], 2);
}
#[test]
fn letter_labels_follow_each_type_and_survive_numeric_ids() {
    for (index, expected) in [
        (0, "A"),
        (25, "Z"),
        (26, "AA"),
        (27, "AB"),
        (51, "AZ"),
        (52, "BA"),
        (701, "ZZ"),
        (702, "AAA"),
    ] {
        assert_eq!(protocol::display_label(index), expected);
    }
    let mut value = fixture();
    let mut second = value["problem_json"]["0"][0].clone();
    second["id"] = json!(99);
    value["problem_json"]["0"]
        .as_array_mut()
        .unwrap()
        .push(second);
    let problems = protocol::problems(&value).unwrap();
    assert_eq!(problems[0].display_label, "A");
    assert_eq!(problems[1].display_label, "B");
    assert_eq!(problems[1].id, "99");
    assert_eq!(problems[2].display_label, "A");
}
#[test]
fn compiler_defaults_dependencies_and_wire_format() {
    assert_eq!(
        CompileOptions::for_language("c", None)
            .unwrap()
            .unwrap()
            .version,
        "c17"
    );
    assert_eq!(
        CompileOptions::for_language("cpp", None)
            .unwrap()
            .unwrap()
            .version,
        "c++20"
    );
    let invalid = CompileOptions {
        version: "c++20".into(),
        enable_asan: false,
        enable_lsan: true,
    };
    assert!(CompileOptions::for_language("cpp", Some(&invalid)).is_err());
    let valid = CompileOptions {
        enable_asan: true,
        ..invalid
    };
    assert_eq!(
        valid.wire(),
        json!({"version":"c++20","enable_asan":true,"enable_lsan":true})
    );
    assert!(CompileOptions::for_language("c", Some(&valid)).is_err());
    assert!(CompileOptions::for_language("py", Some(&valid))
        .unwrap()
        .is_none());
}
#[test]
fn legacy_options_and_language_specific_persistence_remain_readable() {
    let draft: Draft = serde_json::from_value(
        json!({"code":"","language":"cpp","answer":"","options":null,"revision":1}),
    )
    .unwrap();
    assert_eq!(
        CompileOptions::for_language(&draft.language, draft.options.as_ref())
            .unwrap()
            .unwrap()
            .version,
        "c++20"
    );
    let old: CompileOptions =
        serde_json::from_value(json!({"version":"c++14","enable_asan":true,"enable_lsan":false}))
            .unwrap();
    assert_eq!(
        CompileOptions::for_language("cpp", Some(&old))
            .unwrap()
            .unwrap()
            .version,
        "c++14"
    );
    let (_dir, s) = setup();
    let id = s.save_site(input("http://oj.test/")).unwrap();
    let e = s.entry(&id).unwrap();
    s.save_draft(DraftInput {
        site_id: id.clone(),
        contest_id: "12".into(),
        problem_key: "0:1".into(),
        account: e.username.clone(),
        epoch: e.epoch,
        draft: Draft {
            options: Some(old.clone()),
            revision: 2,
            ..draft
        },
    })
    .unwrap();
    assert_eq!(
        s.draft_for_language(&id, "12", "0:1", "cpp")
            .unwrap()
            .unwrap()
            .options,
        Some(old)
    );
}
#[test]
fn single_and_bulk_companion_names_never_include_chinese() {
    let value = fixture();
    let c = protocol::contest(&value).unwrap();
    let p = protocol::problems(&value).unwrap();
    let single = protocol::companion(&defaults()[0], &c, &p[0], "one", 1, false).unwrap();
    let bulk = protocol::companion(&defaults()[0], &c, &p[0], "all", 1, true).unwrap();
    assert_eq!(single["name"], "A");
    assert_eq!(bulk["name"], "A");
    assert_eq!(single["tests"], bulk["tests"]);
    assert_eq!(single["batch"]["size"], 1);
}
#[tokio::test]
async fn python_submission_omits_compiler_options() {
    let mut raw = fixture();
    let mut p = raw["problem_json"]["0"][0].clone();
    p["languages"] = json!({"py":true});
    raw["problem_json"] = json!({"0":[p]});
    let (url, handle) = server(vec![
        (200, raw),
        (200, json!({"count":0,"results":[]})),
        (200, json!({"id":10})),
    ]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    e.state.lock().unwrap().session = Session::Ready;
    s.save_draft(DraftInput {
        site_id: id.clone(),
        account: e.username.clone(),
        epoch: e.epoch,
        contest_id: "12".into(),
        problem_key: "0:1".into(),
        draft: Draft {
            language: "py".into(),
            code: "print(1)".into(),
            revision: 1,
            ..Default::default()
        },
    })
    .unwrap();
    s.submit(SubmitInput {
        site_id: id,
        account: e.username.clone(),
        epoch: e.epoch,
        contest_id: "12".into(),
        problem_key: Some("0:1".into()),
    })
    .await
    .unwrap();
    let requests = handle.join().unwrap();
    let body: Value = serde_json::from_str(requests[2].split_once("\r\n\r\n").unwrap().1).unwrap();
    assert!(body.get("options").is_none());
}
#[test]
fn instance_preferences_persist_across_problems_and_reload() {
    let (dir, s) = setup();
    let id = s.save_site(input("http://oj.test/")).unwrap();
    let e = s.entry(&id).unwrap();
    let preferences = s
        .save_preferences(PreferencesInput {
            site_id: id.clone(),
            account: e.username.clone(),
            epoch: e.epoch,
            expected_revision: 0,
            language: "cpp".into(),
            options: Some(CompileOptions {
                version: "c++17".into(),
                enable_asan: true,
                enable_lsan: true,
            }),
        })
        .unwrap();
    assert_eq!(preferences.revision, 1);
    let data = persistence::read(&dir.path().join("state.json")).unwrap();
    assert_eq!(data.preferences[&id].language, "cpp");
    assert_eq!(
        data.preferences[&id].options().unwrap().unwrap().version,
        "c++17"
    );
    s.save_draft(DraftInput {
        site_id: id.clone(),
        account: e.username.clone(),
        epoch: e.epoch,
        contest_id: "12".into(),
        problem_key: "0:99".into(),
        draft: Draft {
            language: "c".into(),
            revision: 50,
            ..Default::default()
        },
    })
    .unwrap();
    assert_eq!(
        Service::preferences_locked(&s.runtime.lock().unwrap(), &id, &e.username).language,
        "cpp"
    );
    assert!(s
        .save_preferences(PreferencesInput {
            site_id: id,
            account: e.username.clone(),
            epoch: e.epoch,
            expected_revision: 0,
            language: "c".into(),
            options: None
        })
        .is_err());
}
#[test]
fn preferences_are_instance_scoped_and_keep_each_language_options() {
    let (_dir, s) = setup();
    let a = s.save_site(input("http://one.test/")).unwrap();
    let b = s.save_site(input("http://two.test/")).unwrap();
    let e = s.entry(&a).unwrap();
    s.save_preferences(PreferencesInput {
        site_id: a.clone(),
        account: e.username.clone(),
        epoch: e.epoch,
        expected_revision: 0,
        language: "cpp".into(),
        options: Some(CompileOptions {
            version: "c++14".into(),
            enable_asan: true,
            enable_lsan: false,
        }),
    })
    .unwrap();
    let p = s
        .save_preferences(PreferencesInput {
            site_id: a.clone(),
            account: e.username.clone(),
            epoch: e.epoch,
            expected_revision: 1,
            language: "py".into(),
            options: None,
        })
        .unwrap();
    assert_eq!(p.language, "py");
    assert_eq!(p.options_by_language["cpp"].version, "c++14");
    assert_eq!(
        Service::preferences_locked(&s.runtime.lock().unwrap(), &b, "student").language,
        "cpp"
    );
}
#[test]
fn companion_urls_are_resolved_only_with_exact_instance_and_problem() {
    let sites = defaults();
    assert_eq!(
        companion::target(
            &sites,
            "http://172.31.221.67/#/contest/12/?problem=99&type=0"
        )
        .unwrap(),
        ("szu-67".into(), "12".into(), "0:99".into())
    );
    for url in [
        "http://evil.test/#/contest/12/?problem=99&type=0",
        "http://172.31.221.67/#/contest/12/?problem=99&type=3",
        "http://172.31.221.67/#/contest/12/?problem=99&type=0&extra=1",
        "http://172.31.221.67/#//evil.test/contest/12/?problem=99&type=0",
    ] {
        assert!(companion::target(&sites, url).is_err());
    }
}
#[tokio::test]
async fn cph_blank_code_is_rejected_without_touching_the_saved_draft() {
    // cph-ng 的误触（编辑器里还没写代码就按提交）不能覆盖应用内已保存的代码。
    let (url, requests) = probing_server(vec![]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    e.state.lock().unwrap().session = Session::Ready;
    s.save_draft(DraftInput {
        site_id: id.clone(),
        account: e.username.clone(),
        epoch: e.epoch,
        contest_id: "12".into(),
        problem_key: "0:1".into(),
        draft: Draft {
            language: "cpp".into(),
            code: "int main() { return 0; }".into(),
            revision: 1,
            ..Default::default()
        },
    })
    .unwrap();
    s.companion_status(
        27121,
        CompanionStatus {
            connected: true,
            active: true,
            message: String::new(),
        },
    );
    let source_url = format!("{url}#/contest/12/?problem=1&type=0");
    for blank in ["", "   ", "\n\t\n"] {
        let error = s
            .companion_submit(CompanionSubmission {
                url: source_url.clone(),
                source_code: blank.into(),
            })
            .await
            .unwrap_err();
        assert!(error.contains("为空"), "{blank:?} => {error}");
    }
    assert_eq!(
        s.draft_for_language(&id, "12", "0:1", "cpp")
            .unwrap()
            .unwrap()
            .code,
        "int main() { return 0; }"
    );
    // 空代码在联网之前就被拦下，连题面都不会去拉。
    assert!(requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn cph_oversized_code_reports_the_size_limit_separately() {
    let (url, _requests) = probing_server(vec![]);
    let (_dir, s) = setup();
    s.save_site(input(&url)).unwrap();
    s.companion_status(
        27121,
        CompanionStatus {
            connected: true,
            active: true,
            message: String::new(),
        },
    );
    let error = s
        .companion_submit(CompanionSubmission {
            url: format!("{url}#/contest/12/?problem=1&type=0"),
            source_code: "x".repeat(512 * 1024 + 1),
        })
        .await
        .unwrap_err();
    assert!(error.contains("512 KB"), "{error}");
}

#[tokio::test]
async fn cph_submission_uses_instance_options_and_caches_ide_code() {
    let mut raw = fixture();
    raw["problem_json"] = json!({"0":raw["problem_json"]["0"].clone()});
    let (url, handle) = server(vec![
        (200, raw),
        (200, json!({"count":0,"results":[]})),
        (200, json!({"id":123})),
    ]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    e.state.lock().unwrap().session = Session::Ready;
    s.save_preferences(PreferencesInput {
        site_id: id.clone(),
        account: e.username.clone(),
        epoch: e.epoch,
        expected_revision: 0,
        language: "cpp".into(),
        options: Some(CompileOptions {
            version: "c++17".into(),
            enable_asan: true,
            enable_lsan: true,
        }),
    })
    .unwrap();
    s.save_draft(DraftInput {
        site_id: id.clone(),
        account: e.username.clone(),
        epoch: e.epoch,
        contest_id: "12".into(),
        problem_key: "0:1".into(),
        draft: Draft {
            language: "cpp".into(),
            code: "app-code".into(),
            revision: 1,
            ..Default::default()
        },
    })
    .unwrap();
    s.companion_status(
        27121,
        CompanionStatus {
            connected: true,
            active: true,
            message: String::new(),
        },
    );
    let source_url = format!("{url}#/contest/12/?problem=1&type=0");
    let result = s
        .companion_submit(CompanionSubmission {
            url: source_url.clone(),
            source_code: "ide-code".into(),
        })
        .await
        .unwrap();
    assert_eq!(result.submission["id"], 123);
    assert_eq!(
        s.draft_for_language(&id, "12", "0:1", "cpp")
            .unwrap()
            .unwrap()
            .code,
        "ide-code"
    );
    let stored = persistence::read(&s.path).unwrap();
    let draft = &stored.drafts[&draft_key(&id, &e.username, "12", "0:1", "cpp")];
    assert_eq!(draft.code, "ide-code");
    assert_eq!(draft.options.as_ref().unwrap().version, "c++17");
    assert!(draft.revision > 1);
    assert!(s
        .companion_submit(CompanionSubmission {
            url: source_url,
            source_code: "ide-code".into()
        })
        .await
        .unwrap_err()
        .contains("刚刚"));
    let requests = handle.join().unwrap();
    let body: Value = serde_json::from_str(requests[2].split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["code"], "ide-code");
    assert_eq!(body["language"], "cpp");
    assert_eq!(
        body["options"],
        json!({"version":"c++17","enable_asan":true,"enable_lsan":true})
    );
}
#[test]
fn saving_unchanged_companion_configuration_keeps_active_connection() {
    let (_dir, s) = setup();
    s.companion_status(
        27121,
        CompanionStatus {
            connected: true,
            active: true,
            message: String::new(),
        },
    );
    s.configure_companion(true, 27121).unwrap();
    assert!(s.snapshot().companion_status.active);
    s.configure_companion(false, 27121).unwrap();
    assert!(!s.snapshot().companion_status.active);
}

#[tokio::test]
async fn blank_code_is_rejected_before_any_request_or_draft_write() {
    // 空白代码（含只有空白字符）必须在落盘与联网之前被拒：否则 IDE/MCP 的一次
    // 误触会先把用户已保存的代码替换成空串，再返回一个无关的网络错误。
    let (url, requests) = probing_server(vec![]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    e.state.lock().unwrap().session = Session::Ready;
    s.save_draft(DraftInput {
        site_id: id.clone(),
        account: e.username.clone(),
        epoch: e.epoch,
        contest_id: "12".into(),
        problem_key: "0:1".into(),
        draft: Draft {
            language: "cpp".into(),
            code: "int main() { return 0; }".into(),
            revision: 1,
            ..Default::default()
        },
    })
    .unwrap();
    for blank in ["", "   ", "\n\t\n"] {
        let error = s
            .submit_with_code(
                SubmitInput {
                    site_id: id.clone(),
                    contest_id: "12".into(),
                    problem_key: Some("0:1".into()),
                    account: e.username.clone(),
                    epoch: e.epoch,
                },
                Some(blank.into()),
            )
            .await
            .unwrap_err();
        assert!(error.contains("代码"), "{blank:?} => {error}");
    }
    // 原草稿必须原封不动。
    assert_eq!(
        s.draft_for_language(&id, "12", "0:1", "cpp")
            .unwrap()
            .unwrap()
            .code,
        "int main() { return 0; }"
    );
    assert_eq!(
        persistence::read(&s.path).unwrap().drafts[&draft_key(&id, &e.username, "12", "0:1", "cpp")]
            .code,
        "int main() { return 0; }"
    );
    // 一次请求都不该发出。
    assert!(requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn ide_code_is_cached_even_when_the_site_cannot_load_the_paper() {
    let (url, handle) = server(vec![(503, json!({}))]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    e.state.lock().unwrap().session = Session::Ready;
    let code = "  int main() {} \n\n";
    let result = s
        .submit_with_code(
            SubmitInput {
                site_id: id.clone(),
                contest_id: "12".into(),
                problem_key: Some("0:1".into()),
                account: e.username.clone(),
                epoch: e.epoch,
            },
            Some(code.into()),
        )
        .await;
    assert!(result.is_err());
    let stored = persistence::read(&s.path).unwrap();
    assert_eq!(
        stored.drafts[&draft_key(&id, &e.username, "12", "0:1", "cpp")].code,
        code
    );
    assert_eq!(handle.join().unwrap().len(), 1);
}

#[tokio::test]
async fn records_filter_problem_after_pagination_and_scope_uncertainty() {
    let (url, handle) = server(vec![
        (
            200,
            json!({"count":3,"results":[{"id":1,"problem":1,"status":0},{"id":2,"problem":2,"status":-1}]}),
        ),
        (
            200,
            json!({"count":3,"results":[{"id":3,"problem":{"id":"1"},"status":1}]}),
        ),
    ]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    e.state.lock().unwrap().session = Session::Ready;
    {
        let mut r = s.runtime.lock().unwrap();
        for pk in ["0:1", "0:2", "4:1"] {
            r.data.uncertain.insert(
                operation_key(&id, &e.username, "12", Some(pk)),
                json!({"time":0,"problemKey":pk}),
            );
        }
    }
    let records = s.records(&id, "12", 0, Some("1")).await.unwrap();
    assert_eq!(records["records"].as_array().unwrap().len(), 2);
    assert_eq!(records["records"][1]["id"], 3);
    assert_eq!(records["uncertain"].as_array().unwrap().len(), 1);
    let requests = handle.join().unwrap();
    assert!(requests.iter().all(|r| r.contains("problem=1")));
    assert!(requests[1].contains("offset=2"));
}

#[test]
fn noncode_records_never_expose_other_problem_answers() {
    let row = json!({"id":1,"time":"now","choice_submission":{"1":[0],"2":[1]},"fill_in_submission":{"1":["secret"]},"status":0});
    let value = protocol::record_for_problem(&row, 1, "1").unwrap();
    assert_eq!(value["answer"], json!([0]));
    assert_eq!(value["problem"], "1");
    assert!(value.get("choice_submission").is_none());
    assert!(value.get("status").is_none());
    assert!(protocol::record_for_problem(&row, 1, "3").is_none());
}

#[test]
fn sample_spaces_tabs_blank_lines_and_crlf_are_preserved() {
    let mut raw = fixture();
    let text = "\n  1 \t\r\n2  \r\n\r\n";
    raw["problem_json"]["0"][0]["sample_input"] = json!([text]);
    raw["problem_json"]["0"][0]["sample_output"] = json!(["  \t"]);
    let problems = protocol::problems(&raw).unwrap();
    assert_eq!(problems[0].samples[0].input, text);
    assert_eq!(problems[0].samples[0].output, "  \t");
    let payload = protocol::companion(
        &defaults()[0],
        &protocol::contest(&raw).unwrap(),
        &problems[0],
        "batch",
        1,
        false,
    )
    .unwrap();
    assert_eq!(payload["tests"][0]["input"], text);
    assert_eq!(payload["tests"][0]["output"], "  \t\n");
}

#[tokio::test]
async fn completion_uses_all_visible_problem_ids_not_just_a_score_count() {
    let mut raw = fixture();
    raw["problem_json"] = json!({"0": [raw["problem_json"]["0"][0].clone(), {"id":2,"title":"B"}]});
    let (url, handle) = server(vec![
        (200, raw),
        (
            200,
            json!({"data":{"score":5,"submission_info":{"1":{"accepted":true},"2":{"accepted":true},"99":{"accepted":true}}}}),
        ),
    ]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    e.state.lock().unwrap().session = Session::Ready;
    assert_eq!(
        {
            let result = s.progress(&id, "12", false, None, None).await.unwrap();
            json!({"accepted":result["accepted"],"total":result["total"]})
        },
        json!({"accepted":2,"total":2})
    );
    assert!(handle.join().unwrap()[1].starts_with("GET /api/contests/12/self_rank/"));
}
#[tokio::test]
async fn ranking_respects_visibility_and_uses_student_rank_pagination() {
    let mut raw = fixture();
    raw["show_ranking"] = json!(false);
    let (url, handle) = server(vec![(200, raw)]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    e.state.lock().unwrap().session = Session::Ready;
    assert!(s
        .ranking(&id, "12", 0)
        .await
        .unwrap_err()
        .contains("未开放"));
    assert_eq!(handle.join().unwrap().len(), 1);
    let (url, handle) = server(vec![
        (200, fixture()),
        (
            200,
            json!({"count":21,"results":[{"user":{"username":"fixture","name":"测试","secret":"not-exported"},"score":1,"penalty":"00:20:00","submission_info":{"1":{"accepted":true,"time_usage":0,"error":1}}}]}),
        ),
    ]);
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    e.state.lock().unwrap().session = Session::Ready;
    let result = s.ranking(&id, "12", 20).await.unwrap();
    assert_eq!(result["rows"][0]["rank"], 21);
    assert_eq!(result["rows"][0]["problems"]["1"]["seconds"], 0.0);
    assert!(!result.to_string().contains("secret"));
    let requests = handle.join().unwrap();
    assert!(requests[1].starts_with("GET /api/contests/12/rank/?offset=20&limit=20"));
}

#[tokio::test]
async fn progress_cache_is_shared_across_callers_and_manual_refresh_bypasses_it() {
    let mut raw = fixture();
    raw["problem_json"] = json!({"0":raw["problem_json"]["0"].clone()});
    let (url, handle) = server(vec![
        (200, raw.clone()),
        (
            200,
            json!({"data":{"submission_info":{"1":{"accepted":true}}}}),
        ),
        (200, raw),
        (200, json!({"data":{"submission_info":{}}})),
    ]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    e.state.lock().unwrap().session = Session::Ready;
    let (first, second) = tokio::join!(
        s.progress(&id, "12", false, Some(&e.username), Some(e.epoch)),
        s.progress(&id, "12", false, Some(&e.username), Some(e.epoch))
    );
    assert_eq!(first.as_ref().unwrap()["accepted"], 1);
    assert_eq!(first, second);
    assert_eq!(
        s.progress(&id, "12", false, None, None).await.unwrap()["accepted"],
        1
    );
    assert!(s
        .progress(&id, "12", false, Some("wrong-account"), None)
        .await
        .is_err());
    assert!(s
        .progress(&id, "12", false, None, Some(e.epoch + 1))
        .await
        .is_err());
    assert_eq!(
        s.progress(&id, "12", true, None, None).await.unwrap()["accepted"],
        0
    );
    assert_eq!(handle.join().unwrap().len(), 4);
}
#[tokio::test]
async fn terminal_judging_invalidates_only_its_contest_and_only_when_status_changes() {
    let mut raw = fixture();
    raw["problem_json"] = json!({"0":raw["problem_json"]["0"].clone()});
    let judged = json!({"id":11,"contest":{"id":12},"problem":1,"status":0});
    let (url, handle) = server(vec![
        (200, raw.clone()),
        (200, json!({"data":{"submission_info":{}}})),
        (200, judged.clone()),
        (200, raw),
        (
            200,
            json!({"data":{"submission_info":{"1":{"accepted":true}}}}),
        ),
        (200, judged),
    ]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    e.state.lock().unwrap().session = Session::Ready;
    assert_eq!(
        s.progress(&id, "12", false, None, None).await.unwrap()["accepted"],
        0
    );
    e.state.lock().unwrap().progress.insert(
        "99".into(),
        (
            chrono::Utc::now().timestamp_millis(),
            json!({"accepted":1,"total":1}),
        ),
    );
    s.result(&id, "11", 0, Some("1")).await.unwrap();
    assert!(!e.state.lock().unwrap().progress.contains_key("12"));
    assert!(e.state.lock().unwrap().progress.contains_key("99"));
    assert_eq!(
        s.progress(&id, "12", false, None, None).await.unwrap()["accepted"],
        1
    );
    s.result(&id, "11", 0, Some("1")).await.unwrap();
    assert!(e.state.lock().unwrap().progress.contains_key("12"));
    assert_eq!(handle.join().unwrap().len(), 6);
}
#[tokio::test]
async fn expired_progress_is_served_from_cache_and_account_replacement_discards_it() {
    let (url, handle) = server(vec![]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    e.state.lock().unwrap().session = Session::Ready;
    e.state.lock().unwrap().progress.insert(
        "12".into(),
        (
            chrono::Utc::now().timestamp_millis() - 3_600_000,
            json!({"accepted":1,"total":1}),
        ),
    );
    // 缓存先行：过期也立即返回，前台不触发网络。
    assert_eq!(
        s.progress(&id, "12", false, None, None).await.unwrap()["accepted"],
        1
    );
    let mut changed = input(&url);
    changed.id = Some(id.clone());
    changed.username = "other".into();
    s.save_site(changed).unwrap();
    assert!(s
        .entry(&id)
        .unwrap()
        .state
        .lock()
        .unwrap()
        .progress
        .is_empty());
    assert!(handle.join().unwrap().is_empty());
}

#[tokio::test]
async fn snapshot_reports_cached_lists() {
    let (_dir, s) = setup();
    let id = s.save_site(input("http://127.0.0.1:1/")).unwrap();
    let cached = |s: &Service, id: &str| {
        s.snapshot()
            .sites
            .iter()
            .find(|site| site.site.id == id)
            .unwrap()
            .has_cache
    };
    assert!(!cached(&s, &id));
    s.store_groups(
        &id,
        &[Group {
            id: "1".into(),
            name: "班级".into(),
        }],
    );
    assert!(cached(&s, &id));
}

#[tokio::test]
async fn stale_lists_are_returned_without_network() {
    let (url, handle) = server(vec![]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    s.store_groups(
        &id,
        &[Group {
            id: "1".into(),
            name: "班级".into(),
        }],
    );
    s.store_contests(&format!("{id}:1"), &[contest("12", 0, 0, 0)]);
    {
        let mut r = s.runtime.lock().unwrap();
        let stale = chrono::Utc::now().timestamp_millis() - 3_600_000;
        r.data.groups.get_mut(&id).unwrap().updated_at = stale;
        r.data.contests.get_mut(&format!("{id}:1")).unwrap().updated_at = stale;
    }
    assert_eq!(s.groups(&id, false).await.unwrap().len(), 1);
    assert_eq!(s.contests(&id, "1", false).await.unwrap().len(), 1);
    assert!(handle.join().unwrap().is_empty());
}

#[tokio::test]
async fn deadlines_only_probe_started_contests() {
    // 回归：首页待办曾对未开始测验补算进度，服务端对详情返回 404，
    // 而失败进度不入缓存，导致每轮扫描都重试并刷 WARN。
    let detail = fixture();
    let rank = json!({"data":{"submission_info":{"1":{"accepted":true}}}});
    let (url, captured) = probing_server(vec![(200, detail), (200, rank)]);
    let (_dir, s) = setup();
    *s.self_weak.lock().unwrap() = Arc::downgrade(&s);
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    e.state.lock().unwrap().session = Session::Ready;
    s.store_groups(
        &id,
        &[Group {
            id: "1".into(),
            name: "班级".into(),
        }],
    );
    let now = chrono::Utc::now().timestamp_millis();
    s.store_contests(
        &format!("{id}:1"),
        &[
            contest("12", now - 60_000, now + 60_000, now),
            contest("99", now + 60_000, now + 120_000, now),
        ],
    );
    let view = s.deadlines_view();
    assert!(view.complete);
    let rows = view.rows;
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| !r.has_progress));
    // 条件等待：已开始测验的进度补算完成（详情 + self_rank 都到达）。
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        let paths = captured.lock().unwrap().join(" ");
        assert!(!paths.contains("contests/99/"), "未开始测验被探测: {paths}");
        if paths.contains("self_rank") {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "已开始测验未补算进度: {paths}"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    // 留出收尾时间，确认未开始测验在整轮 kick 里始终未被探测。
    std::thread::sleep(std::time::Duration::from_millis(500));
    let paths = captured.lock().unwrap().join(" ");
    assert!(!paths.contains("contests/99/"), "未开始测验被探测: {paths}");
    assert!(
        paths.contains("contests/12/"),
        "已开始测验应补算进度: {paths}"
    );
}

#[tokio::test]
async fn deadlines_view_is_only_complete_with_cached_sites() {
    let (_dir, s) = setup();
    // 没有已登录的站点：无法断言任何待办已经关闭。
    assert!(!s.deadlines_view().complete);

    let id = s.save_site(input("http://127.0.0.1:1")).unwrap();
    // 有账号但没有缓存、会话也未建立：该站点的视图不完整。
    assert!(!s.deadlines_view().complete);

    s.store_groups(
        &id,
        &[Group {
            id: "1".into(),
            name: "班级".into(),
        }],
    );
    // 还缺该 group 的测验缓存。
    assert!(!s.deadlines_view().complete);

    s.store_contests(&format!("{id}:1"), &[]);
    assert!(s.deadlines_view().complete);
}

#[tokio::test]
async fn force_refresh_bypasses_cached_groups() {
    let (url, handle) = server(vec![(200, json!([{"id": 7, "name": "强制"}]))]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    e.state.lock().unwrap().session = Session::Ready;
    s.store_groups(
        &id,
        &[Group {
            id: "1".into(),
            name: "旧".into(),
        }],
    );
    let groups = s.groups(&id, true).await.unwrap();
    assert_eq!(groups[0].name, "强制");
    assert_eq!(handle.join().unwrap().len(), 1);
}

#[tokio::test]
async fn progress_cache_survives_service_restart() {
    let mut raw = fixture();
    raw["problem_json"] = json!({"0":raw["problem_json"]["0"].clone()});
    let (url, handle) = server(vec![
        (200, raw),
        (
            200,
            json!({"data":{"submission_info":{"1":{"accepted":true}}}}),
        ),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.json");
    let credentials = Arc::new(MemoryCredentialStore::default());
    let s = Service::new(None, credentials.clone(), path.clone()).unwrap();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    e.state.lock().unwrap().session = Session::Ready;
    assert_eq!(
        s.progress(&id, "12", false, None, None).await.unwrap()["accepted"],
        1
    );
    assert_eq!(handle.join().unwrap().len(), 2);
    // 重开服务：进度从 SQLite 回填，命中缓存不再触网（原 mock 已关闭）。
    let reopened = Service::new(None, credentials, path).unwrap();
    assert_eq!(
        reopened
            .progress(&id, "12", false, None, None)
            .await
            .unwrap()["accepted"],
        1
    );
}

#[test]
fn reload_synced_accounts_rebuilds_entries_without_restart() {
    let dir = tempfile::tempdir().unwrap();
    let credentials = Arc::new(MemoryCredentialStore::default());
    let service = Service::new(None, credentials.clone(), dir.path().join("state.json")).unwrap();
    let site_id = "szu-53";
    assert!(
        !service
            .snapshot()
            .sites
            .iter()
            .find(|site| site.site.id == site_id)
            .unwrap()
            .enabled
    );

    let raw = r#"{"szu-53":{"username":"student","password":"fixture-password","url":"http://172.31.221.53/","cookies":""}}"#;
    credentials.save_oj_accounts(&raw.to_owned()).unwrap();
    service.reload_accounts_from_store().unwrap();
    let view = service
        .snapshot()
        .sites
        .into_iter()
        .find(|site| site.site.id == site_id)
        .unwrap();
    assert!(view.enabled);
    assert_eq!(view.username, "student");

    credentials.save_oj_accounts(&"{}".to_owned()).unwrap();
    service.reload_accounts_from_store().unwrap();
    let view = service
        .snapshot()
        .sites
        .into_iter()
        .find(|site| site.site.id == site_id)
        .unwrap();
    assert!(!view.enabled);
}

#[tokio::test]
async fn profile_permission_is_captured_and_snapshot_exposes_it() {
    let (url, handle) = server(vec![(
        200,
        json!({"id":9,"username":"student","permission":2}),
    )]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    s.login(&id, &e, None).await.unwrap();
    assert_eq!(e.state.lock().unwrap().permission, Some(2));
    let view = s
        .snapshot()
        .sites
        .into_iter()
        .find(|site| site.site.id == id)
        .unwrap();
    assert_eq!(view.site.permission, Some(2));
    handle.join().unwrap();
}

#[tokio::test]
async fn review_commands_reject_students_before_network() {
    let (_dir, s) = setup();
    let id = s.save_site(input("http://127.0.0.1:9/")).unwrap();
    let e = s.entry(&id).unwrap();
    {
        let mut state = e.state.lock().unwrap();
        state.session = Session::Ready;
        state.permission = Some(3);
    }
    let error = s.managed_contests(&id).await.unwrap_err();
    assert!(error.contains("助教权限"));
}

#[tokio::test]
async fn managed_contests_are_never_cached_or_added_to_deadlines() {
    let row = json!({
        "id": 12,
        "group": {"id": 3, "name": "班级"},
        "title": "测验",
        "begin_time": "2026-10-04T00:00:00+08:00",
        "end_time": "2026-10-05T00:00:00+08:00",
        "is_exam": false,
        "scored_status": "done"
    });
    let (url, handle) = server(vec![
        (200, json!({"count":1,"results":[row.clone()]})),
        (200, json!({"local_time":"2026-10-04T12:00:00+08:00"})),
        (200, json!({"count":1,"results":[row]})),
        (200, json!({"local_time":"2026-10-04T12:00:00+08:00"})),
    ]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    {
        let mut state = e.state.lock().unwrap();
        state.session = Session::Ready;
        state.permission = Some(2);
    }
    let first = s.managed_contests(&id).await.unwrap();
    let second = s.managed_contests(&id).await.unwrap();
    assert_eq!(first.rows.len(), 1);
    assert_eq!(second.rows.len(), 1);
    assert_eq!(first.rows[0].group_name, "班级");
    assert_eq!(first.now, second.now);
    let data = persistence::read(&s.path).unwrap();
    assert!(data.groups.is_empty());
    assert!(data.contests.is_empty());
    assert!(s.deadlines_view().rows.is_empty());
    let requests = handle.join().unwrap();
    assert_eq!(requests.len(), 4);
    assert!(requests[0].starts_with("GET /api/manage/contests/"));
    assert!(requests[1].starts_with("GET /api/info/time/"));
    assert!(requests[2].starts_with("GET /api/manage/contests/"));
}

#[tokio::test]
async fn review_list_reads_grading_flags_from_the_standard_listing() {
    let (url, handle) = server(vec![(
        200,
        json!({
            "count": 11,
            "results": [{
                "id": 77,
                "user": {"id": 9, "username": "s1", "name": "学生"},
                "total_score": 15,
                "judged": true,
                "checked": true
            }]
        }),
    )]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    {
        let mut state = e.state.lock().unwrap();
        state.session = Session::Ready;
        state.permission = Some(2);
    }
    let list = s
        .review_list(&id, "12", Some(" s1 "), 10, 20)
        .await
        .unwrap();
    assert_eq!(list.count, 11);
    assert_eq!(list.rows[0].total_score, 15.);
    assert!(list.rows[0].judged);
    assert!(list.rows[0].checked);
    assert_eq!(
        handle.join().unwrap()[0].lines().next(),
        Some("GET /api/manage/contest-submission/?contest=12&ordering=user__username&offset=10&limit=20&search=s1 HTTP/1.1"),
    );
}

#[tokio::test]
async fn review_detail_skips_missing_submissions_and_only_reads_supported_references() {
    let contest = json!({
        "id": 12,
        "group": {"id": 3, "name": "班级"},
        "title": "测验",
        "description": "",
        "begin_time": "2026-10-04T00:00:00+08:00",
        "end_time": "2026-10-05T00:00:00+08:00",
        "is_exam": false,
        "scored_status": "done",
        "problem_json": {
            "0": [
                {
                    "id": 1,
                    "title": "相加",
                    "description": "<p>计算</p>",
                    "sample_input": ["1 2\n"],
                    "sample_output": ["3"],
                    "languages": ["cpp"],
                    "hint": "提示"
                },
                {"id": 2, "title": "相减", "languages": ["cpp"]}
            ],
            "3": [{"id": 3, "description": "解释"}],
            "4": [{"id": 4, "title": "补全", "languages": ["cpp"]}]
        },
        "problem_score": {"0": {"1": 20, "2": 20}, "3": {"3": 5}, "4": {"4": 5}}
    });
    let (url, handle) = server(vec![
        (200, contest),
        (
            200,
            json!({
                "id": 77,
                "user": {"id": 9, "username": "s1", "name": "学生"},
                "total_score": 15,
                "judged": true,
                "checked": false,
                "coding_score": {"1": {"80": 10, "88": 15}, "2": {"-1": 0}},
                "qa_score": {"3": {"-1": 0}},
                "code_fill_score": {"4": {"-1": 0}}
            }),
        ),
        (
            200,
            json!({"id":88,"code":"print(1)","language":"cpp","status":0,"result":{"data":[]}}),
        ),
        (200, json!({"id":3,"reference_answer":"参考答案"})),
    ]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    {
        let mut state = e.state.lock().unwrap();
        state.session = Session::Ready;
        state.permission = Some(2);
    }
    let detail = s.review_detail(&id, "12", "77").await.unwrap();
    assert_eq!(detail.user.username, "s1");
    assert_eq!(detail.total_score, 15.);
    assert!(detail.judged);
    assert!(!detail.checked);
    assert_eq!(detail.problems.len(), 4);
    assert!(detail.warnings.is_empty());
    let problem = detail.problems.iter().find(|row| row.id == "1").unwrap();
    assert_eq!(problem.submission_id.as_deref(), Some("88"));
    assert_eq!(problem.score, 15.);
    assert_eq!(problem.max_score, 20.);
    assert_eq!(problem.code.as_deref(), Some("print(1)"));
    assert!(problem.reference_answer.is_none());
    for id in ["2", "3", "4"] {
        let row = detail.problems.iter().find(|row| row.id == id).unwrap();
        assert_eq!(row.submission_id.as_deref(), Some("-1"));
        assert_eq!(row.score, 0.);
        assert!(row.load_error.is_none());
        assert!(row.judge.is_none());
    }
    let qa = detail.problems.iter().find(|row| row.id == "3").unwrap();
    assert_eq!(qa.reference_answer, Some(json!("参考答案")));
    let requests = handle.join().unwrap();
    let paths = requests
        .iter()
        .map(|request| request.lines().next().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        paths,
        [
            "GET /api/manage/contests/12/ HTTP/1.1",
            "GET /api/manage/contest-submission/77/ HTTP/1.1",
            "GET /api/code-submission/88/ HTTP/1.1",
            "GET /api/manage/qa-problems/3/ HTTP/1.1",
        ],
    );
}

#[tokio::test]
async fn save_review_sends_platform_payload_and_never_retries_network_errors() {
    let contest = json!({
        "id": 12,
        "group": {"id": 3, "name": "班级"},
        "title": "测验",
        "description": "",
        "begin_time": "2026-10-04T00:00:00+08:00",
        "end_time": "2026-10-05T00:00:00+08:00",
        "is_exam": false,
        "scored_status": "done",
        "problem_json": {
            "0": [{
                "id": 1,
                "title": "相加",
                "description": "",
                "sample_input": ["1 2\n"],
                "sample_output": ["3"],
                "languages": ["cpp"]
            }],
            "1": [{"id": 2, "description": "选择", "choice": ["甲", "乙"], "multiple": false}]
        },
        "problem_score": {"0": {"1": 20}, "1": {"2": 5}}
    });
    let current = json!({
        "coding_score": {"1": {"88": 10, "80": 5}},
        "choice_score": {"2": 3}
    });
    let (url, handle) = server(vec![(200, contest), (200, current), (503, json!({}))]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    {
        let mut state = e.state.lock().unwrap();
        state.session = Session::Ready;
        state.permission = Some(2);
    }
    let mut scores = ReviewScores::default();
    scores.coding.insert(
        "1".into(),
        [("88".into(), 15.)].into_iter().collect(),
    );
    scores.choice.insert("2".into(), 5.);
    let result = s
        .save_review(SaveReviewInput {
            site_id: id.clone(),
            contest_id: "12".into(),
            submission_id: "77".into(),
            scores,
        })
        .await
        .unwrap();
    assert!(!result.saved);
    assert!(result.uncertain);
    let requests = handle.join().unwrap();
    assert_eq!(requests.len(), 3);
    assert!(requests[2].starts_with("PATCH /api/manage/contest-submission/77/"));
    let body: Value = serde_json::from_str(requests[2].split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["coding_score"]["1"]["88"], 15.);
    assert_eq!(body["coding_score"]["1"]["80"], 5.);
    assert_eq!(body["choice_score"]["2"], 5.);
}

#[tokio::test]
async fn review_marks_checked_and_updates_one_score_without_changing_others() {
    let mut contest = fixture();
    contest["problem_json"] = json!({"0": [
        {"id": 1, "title": "A", "languages": ["cpp"]},
        {"id": 2, "title": "B", "languages": ["cpp"]}
    ]});
    contest["problem_score"] = json!({"0": {"1": 20, "2": 20}});
    let mut checked = json!({
        "id": 77,
        "user": {"id": 9, "username": "s1", "name": "学生"},
        "total_score": 10,
        "judged": true,
        "checked": true,
        "coding_score": {"1": {"88": 10}, "2": {"89": 0}}
    });
    let mut unchecked = checked.clone();
    unchecked["checked"] = json!(false);
    let code = json!({"code": "return 0;", "language": "cpp", "status": 0});
    let before = checked.clone();
    checked["coding_score"]["1"]["88"] = json!(15);
    checked["total_score"] = json!(15);
    let (url, handle) = server(vec![
        (200, contest.clone()),
        (200, unchecked),
        (200, json!({})),
        (200, contest.clone()),
        (200, before.clone()),
        (200, code.clone()),
        (200, code.clone()),
        (200, contest.clone()),
        (200, before.clone()),
        (200, json!({})),
        (200, contest),
        (200, checked),
        (200, code.clone()),
        (200, code),
    ]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    {
        let mut state = e.state.lock().unwrap();
        state.session = Session::Ready;
        state.permission = Some(2);
    }
    let input = SaveReviewInput {
        site_id: id,
        contest_id: "12".into(),
        submission_id: "77".into(),
        scores: ReviewScores::default(),
    };
    let marked = s.save_review(input.clone()).await.unwrap();
    assert!(marked.saved);
    let detail = marked.detail.unwrap();
    assert!(detail.checked);
    assert_eq!(detail.total_score, 10.);

    let mut changed = input;
    changed
        .scores
        .coding
        .insert("1".into(), [("88".into(), 15.)].into_iter().collect());
    let updated = s.save_review(changed).await.unwrap();
    assert!(updated.saved);
    let detail = updated.detail.unwrap();
    assert!(detail.checked);
    assert_eq!(detail.total_score, 15.);

    let requests = handle.join().unwrap();
    let patches = requests
        .iter()
        .filter(|request| request.starts_with("PATCH /api/manage/contest-submission/77/"))
        .map(|request| {
            serde_json::from_str::<Value>(request.split_once("\r\n\r\n").unwrap().1).unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(patches.len(), 2);
    assert_eq!(patches[0]["coding_score"], before["coding_score"]);
    assert_eq!(patches[1]["coding_score"]["1"]["88"], 15.);
    assert_eq!(patches[1]["coding_score"]["2"], before["coding_score"]["2"]);
}

#[tokio::test]
async fn review_comment_sends_only_the_comment_to_the_platform() {
    let (url, handle) = server(vec![(200, json!({})), (200, json!({}))]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    {
        let mut state = e.state.lock().unwrap();
        state.session = Session::Ready;
        state.permission = Some(2);
    }
    for kind in [0, 3] {
        let result = s
            .save_review_comment(ReviewCommentInput {
                site_id: id.clone(),
                submission_id: "88".into(),
                kind,
                comment: "请补充边界条件".into(),
            })
            .await
            .unwrap();
        assert!(result.saved);
        assert!(!result.uncertain);
    }
    let requests = handle.join().unwrap();
    for (request, expected) in requests.iter().zip(["code-submission", "qa-submission"]) {
        assert!(request.starts_with(&format!("PATCH /api/manage/{expected}/88/")));
        let body: Value = serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(body, json!({"comment": "请补充边界条件"}));
    }
}

#[tokio::test]
async fn grade_export_reads_all_pages_and_produces_a_readable_excel_workbook() {
    use calamine::{open_workbook, Data, Reader, Xlsx};

    let row = |id, username, total| {
        json!({
            "id": id,
            "user": {"id": id, "username": username, "name": "测试学生"},
            "total_score": total,
            "score_per_type": {"coding_score": total}
        })
    };
    let (url, handle) = server(vec![
        (200, json!({"count": 2, "results": [row(7, "00123", 15.5)]})),
        (200, json!({"count": 2, "results": [row(8, "00124", 0.0)]})),
    ]);
    let (dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    {
        let mut state = e.state.lock().unwrap();
        state.session = Session::Ready;
        state.permission = Some(2);
    }

    let exported = s
        .export_contest_grades(&id, "12", dir.path().join("exports"))
        .await
        .unwrap();
    assert_eq!(exported.count, 2);
    assert_eq!(exported.path.extension().unwrap(), "xlsx");
    let mut workbook: Xlsx<_> = open_workbook(&exported.path).unwrap();
    let sheet = workbook.worksheet_range("测验成绩").unwrap();
    assert_eq!(sheet.height(), 3);
    assert_eq!(
        sheet.get_value((0, 2)),
        Some(&Data::String("OJ 总分".into()))
    );
    assert_eq!(sheet.get_value((1, 0)), Some(&Data::String("00123".into())));
    assert_eq!(sheet.get_value((1, 2)), Some(&Data::Float(15.5)));
    assert_eq!(sheet.get_value((1, 3)), Some(&Data::Float(15.5)));
    assert_eq!(sheet.get_value((2, 0)), Some(&Data::String("00124".into())));
    let requests = handle.join().unwrap();
    assert!(
        requests[0].contains("contest=12&detail=true&ordering=user__username&offset=0&limit=100")
    );
    assert!(
        requests[1].contains("contest=12&detail=true&ordering=user__username&offset=1&limit=100")
    );
}

#[tokio::test]
async fn problem_submissions_and_ta_submission_expose_expected_outputs() {
    let (url, handle) = server(vec![
        (
            200,
            json!({
                "count": 1,
                "results": [{
                    "id": 88,
                    "user": {"id": 9, "username": "s1", "name": "学生"},
                    "language": "cpp",
                    "status": -1,
                    "time": "2026-10-04T12:00:00+08:00",
                    "cpu_time": 10,
                    "real_time": 12,
                    "memory": 1024,
                    "can_view_detail": true
                }]
            }),
        ),
        (
            200,
            json!({
                "id": 88,
                "code": "int main(){}",
                "status": -1,
                "result": {"data": [{"test_case": 1, "result": -1, "output": "4"}]}
            }),
        ),
        (200, json!({"test_output": ["3"], "sample_output": ["3"]})),
    ]);
    let (_dir, s) = setup();
    let id = s.save_site(input(&url)).unwrap();
    let e = s.entry(&id).unwrap();
    {
        let mut state = e.state.lock().unwrap();
        state.session = Session::Ready;
        state.permission = Some(2);
    }
    let list = s
        .problem_submissions(&id, "12", "1", 0, None, None, 0, 20)
        .await
        .unwrap();
    assert_eq!(list.count, 1);
    assert_eq!(list.rows[0].user.username, "s1");
    assert!(list.rows[0].can_view_detail);
    let submission = s.ta_submission(&id, "12", "1", 0, "88").await.unwrap();
    assert_eq!(submission.expected, vec!["3"]);
    assert_eq!(submission.samples, vec!["3"]);
    let requests = handle.join().unwrap();
    assert!(requests[0].contains("contest=12"));
    assert!(requests[0].contains("problem=1"));
    assert!(requests[2].contains("contest=12"));
}

#[test]
fn permission_survives_same_identity_but_resets_when_account_changes() {
    let (_dir, s) = setup();
    let id = s.save_site(input("http://oj.test/")).unwrap();
    {
        let mut r = s.runtime.lock().unwrap();
        r.data
            .sites
            .iter_mut()
            .find(|site| site.id == id)
            .unwrap()
            .permission = Some(2);
    }
    let mut same = input("http://oj.test/");
    same.id = Some(id.clone());
    s.save_site(same).unwrap();
    let permission = || {
        s.snapshot()
            .sites
            .into_iter()
            .find(|site| site.site.id == id)
            .unwrap()
            .site
            .permission
    };
    assert_eq!(permission(), Some(2));
    let mut changed = input("http://oj.test/");
    changed.id = Some(id.clone());
    changed.username = "other".into();
    s.save_site(changed).unwrap();
    assert_eq!(permission(), None);
}

