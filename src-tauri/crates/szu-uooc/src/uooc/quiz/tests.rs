use super::*;
use crate::uooc::{
    ai,
    model::*,
    tests::{course, ok, root, service_test, wait_finished, Server},
};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
const HTML: &str = r#"<form method="post" action="/exam/commit"><input type="hidden" name="task_id" value="99"><input type="hidden" name="nonce" value="private-form-token"><div class="queContainer" id="q1"><div class="ti-q">2+2?</div><label class="ti-a"><input type="radio" name="answers[1]" value="a">4</label><label class="ti-a"><input type="radio" name="answers[1]" value="b">5</label></div></form>"#;
fn json_response(v: Value) -> (u16, Vec<u8>, String) {
    (
        200,
        serde_json::to_vec(&v).unwrap(),
        "Content-Type: application/json\r\n".into(),
    )
}
fn completion(answer: &str) -> Value {
    json!({"id":"test","object":"chat.completion","created":0,"model":"test","choices":[{"index":0,"message":{"role":"assistant","content":json!({"answers":[answer]}).to_string()},"finish_reason":"stop"}]})
}
fn ready(service: &Service) {
    service.change(|s| {
        s.session = SessionStatus::Ready;
        s.user = Some(User {
            id: "7".into(),
            name: "test".into(),
        });
        s.courses = vec![course("42")];
        // 单测不得访问真实题库服务：指向必然拒绝连接的本地端口，保持流程走本地题库与 AI。
        s.settings.qa_server_url = "http://127.0.0.1:1".into();
    });
}

fn set_ai_with_capabilities(
    service: &Service,
    base_url: &str,
    key: &str,
    tool_calling: bool,
    vision: bool,
) {
    let mut config = szu_ai::Config::default();
    config
        .upsert(szu_ai::UpsertProviderInput {
            id: None,
            name: "test".into(),
            vendor: szu_ai::Vendor::OpenAi,
            base_url: base_url.into(),
            api_key: Some(key.into()),
            clear_key: false,
            models: Some(vec![szu_ai::ModelConfig {
                id: "test".into(),
                tool_calling,
                vision,
                ..szu_ai::ModelConfig::default()
            }]),
            model: Some("test".into()),
        })
        .unwrap();
    let id = config.providers[0].id.clone();
    config.set_default(&id, "test").unwrap();
    szu_ai::store::save(service.credentials.as_ref(), &config).unwrap();
}

fn set_ai(service: &Service, base_url: &str, key: &str) {
    set_ai_with_capabilities(service, base_url, key, false, false);
}
#[test]
fn parses_verified_form_without_exposing_hidden_fields_or_executing_script() {
    let url = "https://www.uooc.net.cn/exam/99".parse().unwrap();
    let p = protocol::parse(HTML, &url, "99").unwrap();
    assert!(p.action.is_some());
    let public = serde_json::to_string(&p.questions).unwrap();
    assert!(!public.contains("private-form-token"));
    assert!(!public.contains("nonce"));
    let values = Answers::from([("q1".into(), vec!["a".into()])]);
    let fields = p.answer_fields(&values).unwrap();
    assert!(fields.contains(&("answers[1]".into(), "a".into())));
    assert!(fields.contains(&("nonce".into(), "private-form-token".into())));
    for altered in [
        HTML.replace("/exam/commit", "https://evil.test/commit"),
        HTML.replace("/exam/commit", "/exam/delete"),
        HTML.replace("method=\"post\"", "method=\"get\""),
        HTML.replace("<form ", "<form onsubmit=\"ajax()\" "),
        HTML.replace("value=\"99\"", "value=\"98\""),
    ] {
        assert!(protocol::parse(&altered, &url, "99")
            .unwrap()
            .action
            .is_none());
    }
    assert!(validate_answers(
        &p.questions,
        &Answers::from([("q1".into(), vec!["c".into()])]),
        true
    )
    .is_err());
    assert!(validate_answers(
        &p.questions,
        &Answers::from([("q1".into(), vec!["a".into(), "b".into()])]),
        true
    )
    .is_err());
}
#[tokio::test]
async fn approval_flow_is_atomic_and_never_leaks_credentials_to_ai() {
    let root = root();
    let service = service_test(root.clone());
    ready(&service);
    let passed = Arc::new(AtomicBool::new(false));
    let marked = passed.clone();
    let submits = Arc::new(AtomicUsize::new(0));
    let posted = submits.clone();
    let server = Server::bytes(move |request| {
        if request.path.ends_with("/chat/completions") {
            assert!(!request.headers.contains_key("cookie"));
            assert_eq!(request.headers["authorization"], "Bearer test-ai-key");
            assert!(!request.body.contains("private-form-token"));
            return json_response(completion("a"));
        }
        if request.path.starts_with("/home/course/progress?") {
            return json_response(ok(
                json!({"video_progress_value":100,"test":20,"test_progress_value":if marked.load(Ordering::SeqCst){100}else{0}}),
            ));
        }
        if request.path.starts_with("/home/task/testList?") {
            return json_response(ok(
                json!({"data":[{"res_id":21,"chapter_id":10,"section_id":11}],"page":{"pages":1}}),
            ));
        }
        if request.path.starts_with("/home/learn/getUnitLearn?") {
            return json_response(ok(
                json!([{"id":21,"type":80,"task_id":99,"title":"测验","finished":if marked.load(Ordering::SeqCst){1}else{0}}]),
            ));
        }
        if request.path.starts_with("/exam/getTaskPaper") {
            return (404, b"".to_vec(), String::new());
        }
        if request.path == "/exam/99" {
            return (
                200,
                HTML.as_bytes().to_vec(),
                "Content-Type: text/html\r\n".into(),
            );
        }
        if request.path.starts_with("/home/learn/getCatalogList") {
            return json_response(ok(json!([])));
        }
        if request.path.starts_with("/exam/view") {
            return json_response(ok(json!({})));
        }
        if request.path == "/exam/commit" {
            assert_eq!(request.method, "POST");
            assert_eq!(request.fields()["nonce"], "private-form-token");
            assert_eq!(request.fields()["answers[1]"], "a");
            posted.fetch_add(1, Ordering::SeqCst);
            marked.store(true, Ordering::SeqCst);
            return json_response(json!({"code":1,"msg":"测验通过"}));
        }
        panic!("unexpected route {}", request.path)
    });
    *service.client.write().unwrap() = Arc::new(
        Client::with_base(crate::uooc::session::load(None).unwrap(), &server.base).unwrap(),
    );
    set_ai(&service, &server.base, "test-ai-key");
    service.ai_prefs.lock().unwrap().default_mode = Mode::Approval;
    service.start(vec!["42".into()]).unwrap();
    wait_finished(&service).await;
    let q = service.snapshot().quizzes["7/42"].clone();
    assert_eq!(q.stage, Stage::AwaitingApproval);
    assert_eq!(q.answers["q1"], ["a"]);
    assert_eq!(submits.load(Ordering::SeqCst), 0);
    assert_eq!(
        service.snapshot().tasks[0].status,
        TaskStatus::AwaitingDecision
    );
    assert!(service
        .quiz_edit("42".into(), q.revision - 1, q.answers.clone())
        .is_err());
    service
        .quiz_edit("42".into(), q.revision, q.answers)
        .unwrap();
    let q = service.snapshot().quizzes["7/42"].clone();
    service
        .quiz_action("42".into(), q.revision, Action::Submit)
        .await
        .unwrap();
    assert!(service
        .quiz_action("42".into(), q.revision, Action::Submit)
        .await
        .is_err());
    wait_finished(&service).await;
    assert!(passed.load(Ordering::SeqCst));
    assert_eq!(submits.load(Ordering::SeqCst), 1);
    assert_eq!(service.snapshot().tasks[0].status, TaskStatus::Completed);
    let saved = serde_json::to_string(&service.state_db.load().unwrap().unwrap()).unwrap();
    assert!(!saved.contains("test-ai-key"));
    assert!(!saved.contains("private-form-token"));
    service.change(|s| s.user.as_mut().unwrap().id = "8".into());
    assert!(service.snapshot().quizzes.is_empty());
    std::fs::remove_dir_all(root).unwrap();
}
// 自动测验遇验证码时：暂存官网草稿 + 标记 Manual；正常通过路径不受影响。
// 两个用例共用同一套 mock，只有 /exam/commit 的响应不同。
async fn drive_submit_with_commit_response(commit_response: Value) -> (Arc<Service>, Value, Vec<String>) {
    let root = root();
    let service = service_test(root.clone());
    ready(&service);
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let recorded = seen.clone();
    let passed = Arc::new(AtomicBool::new(false));
    let marked = passed.clone();
    let server = Server::bytes(move |request| {
        recorded.lock().unwrap().push(format!("{} {}", request.method, request.path));
        if request.path.ends_with("/chat/completions") {
            return json_response(completion("a"));
        }
        if request.path.starts_with("/home/course/progress?") {
            return json_response(ok(
                json!({"video_progress_value":100,"test":20,"test_progress_value":if marked.load(Ordering::SeqCst){100}else{0}}),
            ));
        }
        if request.path.starts_with("/home/task/testList?") {
            return json_response(ok(
                json!({"data":[{"res_id":21,"chapter_id":10,"section_id":11}],"page":{"pages":1}}),
            ));
        }
        if request.path.starts_with("/home/learn/getUnitLearn?") {
            return json_response(ok(
                json!([{"id":21,"type":80,"task_id":99,"title":"测验","finished":if marked.load(Ordering::SeqCst){1}else{0}}]),
            ));
        }
        if request.path.starts_with("/exam/getTaskPaper") {
            return (404, b"".to_vec(), String::new());
        }
        if request.path == "/exam/99" {
            return (200, HTML.as_bytes().to_vec(), "Content-Type: text/html\r\n".into());
        }
        if request.path.starts_with("/home/learn/getCatalogList") {
            return json_response(ok(json!([])));
        }
        if request.path.starts_with("/exam/view") {
            return json_response(ok(json!({})));
        }
        if request.path == "/exam/save" {
            assert_eq!(request.method, "POST");
            assert!(request.fields().contains_key("data"), "草稿必须带上答案 data 字段");
            return json_response(ok(json!({})));
        }
        if request.path == "/exam/commit" {
            assert_eq!(request.method, "POST");
            assert_eq!(request.fields()["answers[1]"], "a");
            marked.store(true, Ordering::SeqCst);
            return json_response(commit_response.clone());
        }
        panic!("unexpected route {}", request.path)
    });
    *service.client.write().unwrap() = Arc::new(
        Client::with_base(crate::uooc::session::load(None).unwrap(), &server.base).unwrap(),
    );
    set_ai(&service, &server.base, "test-ai-key");
    service.ai_prefs.lock().unwrap().default_mode = Mode::Approval;
    service.start(vec!["42".into()]).unwrap();
    wait_finished(&service).await;
    let q = service.snapshot().quizzes["7/42"].clone();
    service.quiz_edit("42".into(), q.revision, q.answers.clone()).unwrap();
    let q = service.snapshot().quizzes["7/42"].clone();
    service.quiz_action("42".into(), q.revision, Action::Submit).await.unwrap();
    wait_finished(&service).await;
    let final_q = service.snapshot().quizzes["7/42"].clone();
    let recorded = seen.lock().unwrap().clone();
    // 清理临时目录（Server 需在 service 之后释放，借用其 base 的客户端已持有绝对 URL）。
    std::fs::remove_dir_all(root).unwrap();
    (service, serde_json::to_value(final_q).unwrap(), recorded)
}

#[tokio::test]
async fn quiz_submit_on_captcha_stages_draft_and_marks_manual() {
    let (service, state, seen) = drive_submit_with_commit_response(json!({
        "code": 601,
        "msg": "服务器验证错误",
        "data": ["The Afs SessionId field is required"]
    })).await;
    let q: QuizState = serde_json::from_value(state).unwrap();
    assert_eq!(q.stage, Stage::Manual);
    assert!(!q.submission_uncertain);
    assert!(q.message.contains("人机验证") || q.message.contains("验证码"), "{}", q.message);
    assert!(seen.iter().any(|p| p == "POST /exam/commit"));
    // 暂存成功时才能声称「已暂存」；消息必须给出明确的暂存状态，不能无条件宣称。
    assert!(
        q.message.contains("答案已自动暂存到官网"),
        "暂存成功必须明确告知用户: {}",
        q.message
    );
    assert!(seen.iter().any(|p| p == "POST /exam/save"), "{seen:?}");
    assert_eq!(service.snapshot().tasks[0].status, TaskStatus::AwaitingDecision);
}

#[tokio::test]
async fn quiz_submit_on_captcha_with_failed_draft_does_not_claim_staged() {
    let root = root();
    let service = service_test(root.clone());
    ready(&service);
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let recorded = seen.clone();
    let server = Server::bytes(move |request| {
        recorded.lock().unwrap().push(format!("{} {}", request.method, request.path));
        if request.path.ends_with("/chat/completions") {
            return json_response(completion("a"));
        }
        if request.path.starts_with("/home/course/progress?") {
            return json_response(ok(json!({"video_progress_value":100,"test":20,"test_progress_value":0})));
        }
        if request.path.starts_with("/home/task/testList?") {
            return json_response(ok(
                json!({"data":[{"res_id":21,"chapter_id":10,"section_id":11}],"page":{"pages":1}}),
            ));
        }
        if request.path.starts_with("/home/learn/getUnitLearn?") {
            return json_response(ok(
                json!([{"id":21,"type":80,"task_id":99,"title":"测验","finished":0}]),
            ));
        }
        if request.path.starts_with("/exam/getTaskPaper") {
            return (404, b"".to_vec(), String::new());
        }
        if request.path == "/exam/99" {
            return (200, HTML.as_bytes().to_vec(), "Content-Type: text/html\r\n".into());
        }
        if request.path.starts_with("/home/learn/getCatalogList") {
            return json_response(ok(json!([])));
        }
        if request.path == "/exam/save" {
            // 模拟官网暂存失败。
            return json_response(json!({"code":2,"msg":"草稿保存失败"}));
        }
        if request.path == "/exam/commit" {
            return json_response(json!({
                "code": 601,
                "msg": "服务器验证错误",
                "data": ["The Afs SessionId field is required"]
            }));
        }
        panic!("unexpected route {}", request.path)
    });
    *service.client.write().unwrap() = Arc::new(
        Client::with_base(crate::uooc::session::load(None).unwrap(), &server.base).unwrap(),
    );
    set_ai(&service, &server.base, "test-ai-key");
    service.ai_prefs.lock().unwrap().default_mode = Mode::Approval;
    service.start(vec!["42".into()]).unwrap();
    wait_finished(&service).await;
    let q = service.snapshot().quizzes["7/42"].clone();
    service.quiz_edit("42".into(), q.revision, q.answers.clone()).unwrap();
    let q = service.snapshot().quizzes["7/42"].clone();
    service.quiz_action("42".into(), q.revision, Action::Submit).await.unwrap();
    wait_finished(&service).await;
    let final_q = service.snapshot().quizzes["7/42"].clone();
    std::fs::remove_dir_all(root).unwrap();
    assert_eq!(final_q.stage, Stage::Manual);
    assert!(
        !final_q.message.contains("答案已自动暂存") && !final_q.message.contains("已暂存"),
        "暂存失败时禁止声称已暂存: {}",
        final_q.message
    );
    assert!(
        final_q.message.contains("暂存失败"),
        "暂存失败必须明确告知用户: {}",
        final_q.message
    );
}

#[tokio::test]
async fn quiz_manual_branch_without_action_never_claims_staging() {
    let root = root();
    let service = service_test(root.clone());
    ready(&service);
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let recorded = seen.clone();
    // 没有可验证的提交协议（form action 缺失），后端标记 Manual 但不应暂存答案。
    let html = HTML.replace(" action=\"/exam/commit\"", "");
    let server = Server::bytes(move |request| {
        recorded.lock().unwrap().push(format!("{} {}", request.method, request.path));
        if request.path.ends_with("/chat/completions") {
            return json_response(completion("a"));
        }
        if request.path.starts_with("/home/course/progress?") {
            return json_response(ok(json!({"video_progress_value":100,"test":20,"test_progress_value":0})));
        }
        if request.path.starts_with("/home/task/testList?") {
            return json_response(ok(
                json!({"data":[{"res_id":21,"chapter_id":10,"section_id":11}],"page":{"pages":1}}),
            ));
        }
        if request.path.starts_with("/home/learn/getUnitLearn?") {
            return json_response(ok(
                json!([{"id":21,"type":80,"task_id":99,"title":"测验","finished":0}]),
            ));
        }
        if request.path.starts_with("/exam/getTaskPaper") {
            return (404, b"".to_vec(), String::new());
        }
        if request.path == "/exam/99" {
            return (200, html.as_bytes().to_vec(), "Content-Type: text/html\r\n".into());
        }
        if request.path.starts_with("/home/learn/getCatalogList") {
            return json_response(ok(json!([])));
        }
        panic!("unexpected route {}", request.path)
    });
    *service.client.write().unwrap() = Arc::new(
        Client::with_base(crate::uooc::session::load(None).unwrap(), &server.base).unwrap(),
    );
    set_ai(&service, &server.base, "test-ai-key");
    service.ai_prefs.lock().unwrap().default_mode = Mode::Approval;
    service.start(vec!["42".into()]).unwrap();
    wait_finished(&service).await;
    let q = service.snapshot().quizzes["7/42"].clone();
    service.quiz_edit("42".into(), q.revision, q.answers.clone()).unwrap();
    let q = service.snapshot().quizzes["7/42"].clone();
    service.quiz_action("42".into(), q.revision, Action::Submit).await.unwrap();
    wait_finished(&service).await;
    let final_q = service.snapshot().quizzes["7/42"].clone();
    let recorded = seen.lock().unwrap().clone();
    std::fs::remove_dir_all(root).unwrap();
    assert_eq!(final_q.stage, Stage::Manual);
    assert!(final_q.message.contains("需要在官网完成验证后提交"), "{}", final_q.message);
    assert!(
        !final_q.message.contains("已暂存") && !final_q.message.contains("暂存"),
        "没有调用暂存不得声称已暂存: {}",
        final_q.message
    );
    assert!(!recorded.iter().any(|p| p == "POST /exam/save"), "{recorded:?}");
    // 确认确实进入了 submit 分支（再次抓取试卷），而不是只检查初始装载状态。
    assert!(
        recorded.iter().filter(|p| **p == "GET /exam/99").count() >= 2,
        "应重新抓取试卷后进入手动分支: {recorded:?}"
    );
}

#[tokio::test]
async fn quiz_submit_on_business_fail_verdict_marks_failed_without_polling() {
    let root = root();
    let service = service_test(root.clone());
    ready(&service);
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let recorded = seen.clone();
    let view_calls = Arc::new(AtomicUsize::new(0));
    let views = view_calls.clone();
    let server = Server::bytes(move |request| {
        recorded.lock().unwrap().push(format!("{} {}", request.method, request.path));
        if request.path.ends_with("/chat/completions") {
            return json_response(completion("a"));
        }
        if request.path.starts_with("/home/course/progress?") {
            return json_response(ok(json!({"video_progress_value":100,"test":20,"test_progress_value":0})));
        }
        if request.path.starts_with("/home/task/testList?") {
            return json_response(ok(
                json!({"data":[{"res_id":21,"chapter_id":10,"section_id":11}],"page":{"pages":1}}),
            ));
        }
        if request.path.starts_with("/home/learn/getUnitLearn?") {
            return json_response(ok(
                json!([{"id":21,"type":80,"task_id":99,"title":"测验","finished":0}]),
            ));
        }
        if request.path.starts_with("/exam/getTaskPaper") {
            return (404, b"".to_vec(), String::new());
        }
        if request.path == "/exam/99" {
            return (200, HTML.as_bytes().to_vec(), "Content-Type: text/html\r\n".into());
        }
        if request.path.starts_with("/home/learn/getCatalogList") {
            return json_response(ok(json!([])));
        }
        if request.path.starts_with("/exam/view") {
            views.fetch_add(1, Ordering::SeqCst);
            return json_response(json!({"code":1,"data":{"questions":[
                {
                    "id": 1,
                    "question": "2+2?",
                    "type": "10",
                    "type_text": "单选题",
                    "options_app": [
                        {"key": "a", "value": "4"},
                        {"key": "b", "value": "5"}
                    ],
                    "answer": ["a"],
                    "student_answer": ["b"],
                    "score": "20.00",
                    "grade_score": "0.00"
                }
            ]}}));
        }
        if request.path == "/exam/commit" {
            return json_response(json!({"code":2,"msg":"测验未通过"}));
        }
        panic!("unexpected route {}", request.path)
    });
    *service.client.write().unwrap() = Arc::new(
        Client::with_base(crate::uooc::session::load(None).unwrap(), &server.base).unwrap(),
    );
    set_ai(&service, &server.base, "test-ai-key");
    service.ai_prefs.lock().unwrap().default_mode = Mode::Approval;
    service.start(vec!["42".into()]).unwrap();
    wait_finished(&service).await;
    let q = service.snapshot().quizzes["7/42"].clone();
    service.quiz_edit("42".into(), q.revision, q.answers.clone()).unwrap();
    let q = service.snapshot().quizzes["7/42"].clone();
    service.quiz_action("42".into(), q.revision, Action::Submit).await.unwrap();
    wait_finished(&service).await;
    let final_q = service.snapshot().quizzes["7/42"].clone();
    let recorded = seen.lock().unwrap().clone();
    let views = view_calls.load(Ordering::SeqCst);
    std::fs::remove_dir_all(root).unwrap();
    assert_eq!(final_q.stage, Stage::Failed, "消息: {}", final_q.message);
    assert!(!final_q.submission_uncertain);
    // 失败应在提交后立即判定，不进入 5×2s 的结果轮询。
    assert!(
        recorded.iter().filter(|p| **p == "GET /home/learn/getUnitLearn?cid=42").count() <= 2,
        "失败分支不应轮询测验列表 5 次: {recorded:?}"
    );
    // 失败分支必须走 /exam/view 验证并把答案写入题库。
    assert!(views >= 1, "失败分支应通过 /exam/view 核对题目: {recorded:?}");
    let qa_db = service.get_qa_db().await.unwrap();
    assert!(
        qa_db.count_questions().await.unwrap() > 0,
        "失败分支应记录题目正误到题库"
    );
}

#[tokio::test]
async fn quiz_submit_with_normal_verdict_still_passes() {
    let (_service, state, seen) = drive_submit_with_commit_response(json!({
        "code": 1, "msg": "测验通过"
    })).await;
    let q: QuizState = serde_json::from_value(state).unwrap();
    assert_eq!(q.stage, Stage::Passed);
    assert!(!q.submission_uncertain);
    assert!(!seen.iter().any(|p| p == "POST /exam/save"), "{seen:?}");
}

#[tokio::test]
async fn supervised_dry_run_never_calls_ai_or_submits_without_user_choice() {
    let root = root();
    let service = service_test(root.clone());
    ready(&service);
    let calls = Arc::new(Mutex::new(vec![]));
    let observed = calls.clone();
    let server = Server::bytes(move |request| {
        assert_eq!(request.method, "GET");
        observed.lock().unwrap().push(request.path.clone());
        if request.path.starts_with("/home/course/progress?") {
            return json_response(ok(json!({"video_progress_value":100,"test":20})));
        }
        if request.path.starts_with("/home/task/testList?") {
            return json_response(ok(
                json!({"data":[{"res_id":21,"chapter_id":10,"section_id":11}],"page":{"pages":1}}),
            ));
        }
        if request.path.starts_with("/home/learn/getUnitLearn?") {
            return json_response(ok(
                json!([{"id":21,"type":80,"task_id":99,"title":"测验","finished":0}]),
            ));
        }
        if request.path.starts_with("/home/learn/getCatalogList") {
            return (404, b"".to_vec(), String::new());
        }
        if request.path.starts_with("/exam/getTaskPaper") {
            return (404, b"".to_vec(), String::new());
        }
        assert_eq!(request.path, "/exam/99");
        (200, HTML.as_bytes().to_vec(), String::new())
    });
    *service.client.write().unwrap() = Arc::new(
        Client::with_base(crate::uooc::session::load(None).unwrap(), &server.base).unwrap(),
    );
    service.quiz_policy("42".into(), Mode::Supervised).unwrap();
    service.change(|s| s.settings.dry_run = true);
    service.start(vec!["42".into()]).unwrap();
    wait_finished(&service).await;
    let q = service.snapshot().quizzes["7/42"].clone();
    assert_eq!(q.stage, Stage::AwaitingChoice);
    assert!(q.answers.is_empty());
    service
        .quiz_edit(
            "42".into(),
            q.revision,
            Answers::from([("q1".into(), vec!["a".into()])]),
        )
        .unwrap();
    let q = service.snapshot().quizzes["7/42"].clone();
    assert!(service
        .quiz_action("42".into(), q.revision, Action::Submit)
        .await
        .is_err());
    assert!(calls.lock().unwrap().iter().all(|p| !p.contains("commit")));
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn cached_question_images_restore_and_corruption_invalidates_approval() {
    let root = root();
    let image = "data:image/png;base64,aGVsbG8=".to_owned();
    let mut q = protocol::parse(
        HTML,
        &"https://www.uooc.net.cn/exam/99".parse().unwrap(),
        "99",
    )
    .unwrap()
    .questions
    .remove(0);
    q.images = vec![image.clone()];
    let states = BTreeMap::from([(
        "7/42".into(),
        QuizState {
            account_id: "7".into(),
            cid: "42".into(),
            signature: "approved".into(),
            stage: Stage::AwaitingApproval,
            questions: vec![q],
            ..Default::default()
        },
    )]);
    let saved = super::saved(&states, &root).unwrap();
    let reference = saved["7/42"].questions[0].images[0].clone();
    assert!(reference.starts_with("cached:"));
    assert!(!serde_json::to_string(&saved).unwrap().contains("base64"));
    let mut restored = saved.clone();
    restore_media(&mut restored, &root);
    assert_eq!(restored["7/42"].questions[0].images, [image]);
    let file = root.join("quiz-media").join(format!(
        "{}.json",
        reference.strip_prefix("cached:").unwrap()
    ));
    std::fs::write(&file, "\"data:image/png;base64,bad\"").unwrap();
    let mut broken = saved;
    restore_media(&mut broken, &root);
    // 图片缓存损坏不应把已确认的测验状态打回未作答，只提示图片需要重新加载。
    assert_eq!(broken["7/42"].stage, Stage::AwaitingApproval);
    assert_eq!(broken["7/42"].signature, "approved");
    assert!(broken["7/42"].message.contains("图片缓存"));
    // 用空占位代替删除，保持后续图片与 Markdown 引用顺序一致。
    assert_eq!(broken["7/42"].questions[0].images, [String::new()]);
    assert!(!file.exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn submission_acknowledgement_is_not_a_pass_result() {
    assert_eq!(
        protocol::verdict(br#"{"code":1,"data":{"finished":1}}"#),
        None
    );
    assert_eq!(
        protocol::verdict(
            "<div class='queContainer'><div class='layui-layer-content'>测验通过</div></div>"
                .as_bytes()
        ),
        None
    );
    assert_eq!(
        protocol::verdict("<div class='layui-layer-content'>请重新提交测验</div>".as_bytes()),
        Some(false)
    );
    assert_eq!(
        protocol::verdict("{\"code\":1,\"msg\":\"测验通过\"}".as_bytes()),
        Some(true)
    );
}

#[tokio::test]
async fn yolo_gate_resumes_video_only_after_confirmed_quiz_completion() {
    let root = root();
    let service = service_test(root.clone());
    ready(&service);
    let events = Arc::new(Mutex::new(Vec::<String>::new()));
    let recorded = events.clone();
    let video_one = Arc::new(AtomicBool::new(false));
    let first = video_one.clone();
    let quiz_pass = Arc::new(AtomicBool::new(false));
    let passed = quiz_pass.clone();
    let video_two = Arc::new(AtomicBool::new(false));
    let second = video_two.clone();
    let server = Server::bytes(move |request| {
        if request.path.ends_with("/chat/completions") {
            return json_response(completion("a"));
        }
        if request.path.starts_with("/home/course/progress?") {
            return json_response(ok(
                json!({"video_progress_value":if second.load(Ordering::SeqCst){100}else{0},"test":20}),
            ));
        }
        if request.path.starts_with("/home/learn/getCatalogList?") {
            return json_response(ok(json!([{"id":10,"children":[{"id":11},{"id":12}]}])));
        }
        if request.path.starts_with("/home/task/testList?") {
            return json_response(ok(
                json!({"data":[{"res_id":21,"chapter_id":10,"section_id":11}],"page":{"pages":1}}),
            ));
        }
        if request.path.starts_with("/home/learn/getUnitLearn?") {
            if request.fields()["section_id"] == "12" {
                if !passed.load(Ordering::SeqCst) {
                    return json_response(json!({"code":600}));
                }
                return json_response(ok(
                    json!([{"id":22,"type":10,"title":"视频二","finished":i32::from(second.load(Ordering::SeqCst)),"video_url":{"main":{"source":"https://example.org/v2.mp4"}}}]),
                ));
            }
            return json_response(ok(json!([
                {"id":20,"type":10,"title":"视频一","finished":i32::from(first.load(Ordering::SeqCst)),"video_url":{"main":{"source":"https://example.org/v1.mp4"}}},
                {"id":21,"type":80,"task_id":99,"title":"测验","finished":i32::from(passed.load(Ordering::SeqCst))}
            ])));
        }
        if request.path == "/home/learn/markVideoLearn" {
            let rid = request.fields()["resource_id"].clone();
            if rid == "20" {
                first.store(true, Ordering::SeqCst);
            } else {
                assert!(passed.load(Ordering::SeqCst));
                second.store(true, Ordering::SeqCst);
            }
            recorded.lock().unwrap().push(format!("video-{rid}"));
            return json_response(ok(json!({"finished":1})));
        }
        if request.path.starts_with("/exam/getTaskPaper") {
            return (404, b"".to_vec(), String::new());
        }
        if request.path == "/exam/99" {
            return (200, HTML.as_bytes().to_vec(), String::new());
        }
        if request.path.starts_with("/home/learn/getCatalogList") {
            return json_response(ok(json!([])));
        }
        if request.path.starts_with("/exam/view") {
            return json_response(ok(json!({})));
        }
        if request.path == "/exam/commit" {
            assert!(first.load(Ordering::SeqCst));
            recorded.lock().unwrap().push("quiz".into());
            passed.store(true, Ordering::SeqCst);
            return json_response(json!({"code":1,"msg":"测验通过"}));
        }
        panic!("unexpected route {}", request.path)
    });
    *service.client.write().unwrap() = Arc::new(
        Client::with_base(crate::uooc::session::load(None).unwrap(), &server.base).unwrap(),
    );
    {
        set_ai(&service, &server.base, "test-key");
        service.ai_prefs.lock().unwrap().default_mode = Mode::Yolo;
    }
    for rid in ["20", "22"] {
        service
            .durations
            .get_or_probe("42", rid, &CancellationToken::new(), || async { Ok(5.0) })
            .await
            .unwrap();
    }
    service.start(vec!["42".into()]).unwrap();
    wait_finished(&service).await;
    assert_eq!(*events.lock().unwrap(), ["video-20", "quiz", "video-22"]);
    assert_eq!(service.snapshot().tasks[0].status, TaskStatus::Completed);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn ai_injects_labeled_question_images_and_degrades_when_unsupported() {
    let root = root();
    let service = service_test(root.clone());
    ready(&service);
    let calls = Arc::new(AtomicUsize::new(0));
    let bodies = Arc::new(Mutex::new(Vec::<String>::new()));
    let n = calls.clone();
    let recorded = bodies.clone();
    let server = Server::bytes(move |request| {
        if !request.path.ends_with("/chat/completions") {
            return (404, b"".to_vec(), String::new());
        }
        let body: Value = serde_json::from_str(&request.body).unwrap();
        let content = body["messages"][1]["content"].clone();
        recorded.lock().unwrap().push(content.to_string());
        if content.to_string().contains("image_url") {
            assert_eq!(n.fetch_add(1, Ordering::SeqCst), 0);
            return (
                400,
                serde_json::to_vec(&json!({
                    "error": {
                        "message": "this model does not support image input",
                        "type": "invalid_request_error"
                    }
                }))
                .unwrap(),
                "Content-Type: application/json\r\n".into(),
            );
        }
        (
            200,
            serde_json::to_vec(&completion("a")).unwrap(),
            "Content-Type: application/json\r\n".into(),
        )
    });
    {
        // Reactive vision fallback still needs a model advertised as vision-capable.
        set_ai_with_capabilities(&service, &server.base, "main-key", false, true);
        service.ai_prefs.lock().unwrap().web_search = false;
    }
    let question = Question {
        id: "q1".into(),
        text: "如图 ![曲线图](https://www.uooc.net.cn/a.png) 求面积".into(),
        kind: Kind::Single,
        options: vec![
            OptionItem {
                id: "A".into(),
                text: "![选项图](https://www.uooc.net.cn/b.png)".into(),
            },
            OptionItem {
                id: "B".into(),
                text: "2".into(),
            },
        ],
        blanks: 0,
        images: vec![
            "data:image/png;base64,AAAA".into(),
            "data:image/png;base64,BBBB".into(),
        ],
        question_type_code: None,
    };

    let (answers, reviews, _sessions, error) = ai::generate(
        &service,
        &[question],
        &std::collections::BTreeMap::new(),
        &CancellationToken::new(),
        None,
        &[],
    )
    .await;

    assert!(error.is_none());
    assert_eq!(answers["q1"], ["A"]);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let bodies = bodies.lock().unwrap();
    assert_eq!(bodies.len(), 2);
    assert!(bodies[0].contains("[题目 q1 题干图片 1/1]"));
    assert!(bodies[0].contains("[题目 q1 选项 A 图片 1/1]"));
    assert!(bodies[0].contains("data:image/png;base64,AAAA"));
    // 降级重试不再包含任何图片或 Markdown 图片语法。
    assert!(!bodies[1].contains("image_url"));
    assert!(!bodies[1].contains("data:image"));
    assert!(!bodies[1].contains("![曲线图]"));
    assert!(bodies[1].contains("曲线图"));
    assert!(bodies[1].contains("求面积"));
    assert!(reviews
        .iter()
        .any(|review| review.message.contains("不支持图片输入")));

    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn ai_disables_web_search_and_reviews_when_model_lacks_tool_calling() {
    let root = root();
    let service = service_test(root.clone());
    ready(&service);
    let bodies = Arc::new(Mutex::new(Vec::<String>::new()));
    let recorded = bodies.clone();
    let server = Server::bytes(move |request| {
        if !request.path.ends_with("/chat/completions") {
            return (404, b"".to_vec(), String::new());
        }
        recorded.lock().unwrap().push(request.body.clone());
        json_response(completion("a"))
    });
    set_ai_with_capabilities(&service, &server.base, "key", false, false);
    service.ai_prefs.lock().unwrap().web_search = true;
    let question = Question {
        id: "q1".into(),
        text: "2+2?".into(),
        kind: Kind::Single,
        options: vec![
            OptionItem { id: "A".into(), text: "4".into() },
            OptionItem { id: "B".into(), text: "5".into() },
        ],
        blanks: 0,
        images: Vec::new(),
        question_type_code: None,
    };

    let (answers, reviews, sessions, error) = ai::generate(
        &service,
        &[question],
        &std::collections::BTreeMap::new(),
        &CancellationToken::new(),
        None,
        &[],
    )
    .await;

    assert!(error.is_none());
    assert_eq!(answers["q1"], ["A"]);
    // One warning review per question plus the normal AI recommendation review.
    assert_eq!(reviews.len(), 2);
    assert!(reviews.iter().any(|review| review.question_id == "q1"
        && review.message.contains("不支持工具调用")));
    let bodies = bodies.lock().unwrap();
    assert_eq!(bodies.len(), 1);
    let body = &bodies[0];
    assert!(!body.contains("web_search"), "tools must not be advertised: {body}");
    assert!(!sessions.is_empty());
    assert!(!sessions[0].prompt.contains("web_search"));
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn ai_degrades_web_search_without_hard_error_when_key_missing_and_no_tool_calling() {
    let root = root();
    let service = service_test(root.clone());
    ready(&service);
    let bodies = Arc::new(Mutex::new(Vec::<String>::new()));
    let recorded = bodies.clone();
    let server = Server::bytes(move |request| {
        if !request.path.ends_with("/chat/completions") {
            return (404, b"".to_vec(), String::new());
        }
        recorded.lock().unwrap().push(request.body.clone());
        json_response(completion("a"))
    });
    // Provider needs a key (OpenAi) but it is empty; model has no tool calling.
    set_ai_with_capabilities(&service, &server.base, "", false, false);
    service.ai_prefs.lock().unwrap().web_search = true;
    let question = Question {
        id: "q1".into(),
        text: "2+2?".into(),
        kind: Kind::Single,
        options: vec![
            OptionItem { id: "A".into(), text: "4".into() },
            OptionItem { id: "B".into(), text: "5".into() },
        ],
        blanks: 0,
        images: Vec::new(),
        question_type_code: None,
    };

    let (answers, reviews, _sessions, error) = ai::generate(
        &service,
        &[question],
        &std::collections::BTreeMap::new(),
        &CancellationToken::new(),
        None,
        &[],
    )
    .await;

    assert!(
        error.is_none(),
        "missing API key must not abort when web search will be disabled anyway: {error:?}"
    );
    assert_eq!(answers["q1"], ["A"]);
    assert!(
        reviews
            .iter()
            .any(|review| review.message.contains("不支持工具调用")),
        "must carry the graceful degradation review"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn ai_without_vision_does_not_fetch_or_advertise_images() {
    let root = root();
    let service = service_test(root.clone());
    ready(&service);
    let hits = Arc::new(Mutex::new(Vec::<String>::new()));
    let observed = hits.clone();
    let qa_server = Server::bytes(move |request| {
        observed.lock().unwrap().push(request.path.clone());
        (404, b"missing".to_vec(), String::new())
    });
    service.change(|s| s.settings.qa_server_url = qa_server.base.clone());

    let bodies = Arc::new(Mutex::new(Vec::<String>::new()));
    let recorded = bodies.clone();
    let model_server = Server::bytes(move |request| {
        if !request.path.ends_with("/chat/completions") {
            return (404, b"".to_vec(), String::new());
        }
        recorded.lock().unwrap().push(request.body.clone());
        json_response(completion("a"))
    });
    set_ai_with_capabilities(&service, &model_server.base, "key", false, false);
    service.ai_prefs.lock().unwrap().web_search = false;
    let question = Question {
        id: "q1".into(),
        text: "如图 ![图](#<qa-pic>) 求面积".into(),
        kind: Kind::Single,
        options: vec![
            OptionItem { id: "A".into(), text: "4".into() },
            OptionItem { id: "B".into(), text: "5".into() },
        ],
        blanks: 0,
        images: Vec::new(),
        question_type_code: None,
    };

    let (answers, _reviews, _sessions, error) = ai::generate(
        &service,
        &[question],
        &std::collections::BTreeMap::new(),
        &CancellationToken::new(),
        None,
        &[],
    )
    .await;

    assert!(error.is_none());
    assert_eq!(answers["q1"], ["A"]);
    assert!(
        hits.lock().unwrap().is_empty(),
        "no image fetch must happen for a model without vision"
    );
    let bodies = bodies.lock().unwrap();
    assert_eq!(bodies.len(), 1);
    let outer: Value = serde_json::from_str(&bodies[0]).unwrap();
    let user_message = outer["messages"][1]["content"].as_str().unwrap().to_string();
    let prompt: Value = serde_json::from_str(&user_message).unwrap();
    assert_eq!(
        prompt["questions"][0]["image_count"].as_u64(),
        Some(0),
        "prompt must not advertise images: {}",
        user_message
    );
    assert!(!bodies[0].contains("image_url"));
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn ai_skips_images_upfront_when_model_lacks_vision() {
    let root = root();
    let service = service_test(root.clone());
    ready(&service);
    let bodies = Arc::new(Mutex::new(Vec::<String>::new()));
    let recorded = bodies.clone();
    let server = Server::bytes(move |request| {
        if !request.path.ends_with("/chat/completions") {
            return (404, b"".to_vec(), String::new());
        }
        recorded.lock().unwrap().push(request.body.clone());
        json_response(completion("a"))
    });
    set_ai_with_capabilities(&service, &server.base, "key", false, false);
    service.ai_prefs.lock().unwrap().web_search = false;
    let question = Question {
        id: "q1".into(),
        text: "如图 ![图](https://www.uooc.net.cn/a.png)".into(),
        kind: Kind::Single,
        options: vec![
            OptionItem { id: "A".into(), text: "4".into() },
            OptionItem { id: "B".into(), text: "5".into() },
        ],
        blanks: 0,
        images: vec!["data:image/png;base64,AAAA".into()],
        question_type_code: None,
    };

    let (answers, reviews, _sessions, error) = ai::generate(
        &service,
        &[question],
        &std::collections::BTreeMap::new(),
        &CancellationToken::new(),
        None,
        &[],
    )
    .await;

    assert!(error.is_none());
    assert_eq!(answers["q1"], ["A"]);
    let bodies = bodies.lock().unwrap();
    assert_eq!(bodies.len(), 1, "no reactive fallback should be needed");
    let body = &bodies[0];
    assert!(!body.contains("image_url"), "images must not be sent: {body}");
    assert!(!body.contains("data:image"));
    assert!(reviews.iter().any(|review| review.message.contains("不支持图片输入")));
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn subjective_images_deduplicate_stem_and_caller_references() {
    let root = root();
    let service = service_test(root.clone());
    ready(&service);
    let bodies = Arc::new(Mutex::new(Vec::<String>::new()));
    let recorded = bodies.clone();
    let server = Server::bytes(move |request| {
        if !request.path.ends_with("/chat/completions") {
            return (404, b"".to_vec(), String::new());
        }
        recorded.lock().unwrap().push(request.body.clone());
        json_response(completion("a"))
    });
    set_ai_with_capabilities(&service, &server.base, "key", false, true);
    service.ai_prefs.lock().unwrap().web_search = false;

    const PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFAAH/q842iQAAAABJRU5ErkJggg==";
    let uri = format!("data:image/png;base64,{PNG_B64}");
    let answer = ai::generate_subjective_answer(
        &service,
        &format!("如图 ![图]({uri}) 作答"),
        None,
        &[],
        &[uri.clone()],
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert!(!answer.trim().is_empty());
    let bodies = bodies.lock().unwrap();
    assert_eq!(bodies.len(), 1);
    let req: Value = serde_json::from_str(&bodies[0]).unwrap();
    let image_urls = req["messages"][1]["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|block| block["type"] == "image_url")
        .count();
    assert_eq!(
        image_urls, 1,
        "same image from stem and caller must be sent only once: {}",
        bodies[0]
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn bank_upsert_keeps_confirmed_answers_and_uploaded_flag() {
    use super::qa::{LocalBankAnswer, LocalBankQuestion, QaUploadOption};

    let dir = tempfile::tempdir().unwrap();
    let db = super::db::QaDatabase::open(&dir.path().join("bank.db"))
        .await
        .unwrap();

    let mut question = LocalBankQuestion {
        cid: "c".into(),
        course_name: Some("课程".into()),
        tid: "t".into(),
        task_name: Some("测验".into()),
        question_id: "q1".into(),
        question_type: "single".into(),
        stem: Some("题干".into()),
        options: Some(vec![
            QaUploadOption {
                id: "A".into(),
                text: "甲".into(),
            },
            QaUploadOption {
                id: "B".into(),
                text: "乙".into(),
            },
        ]),
        blanks: 0,
        answers: vec![LocalBankAnswer {
            id: None,
            values: vec![json!("A")],
            is_correct: true,
            source: "local".into(),
            confidence: 1.0,
        }],
        correct_answers: vec!["A".into()],
        images: Vec::new(),
        uploaded: true,
        updated_at_ms: 1,
    };
    db.upsert_bank_question(&question, Some("c"), Some("t"))
        .await
        .unwrap();

    // 重建题库时，新解析往往拿不到答案，也没有 uploaded 标记。
    question.answers.clear();
    question.correct_answers.clear();
    question.uploaded = false;
    question.updated_at_ms = 2;
    db.upsert_bank_question(&question, Some("c"), Some("t"))
        .await
        .unwrap();

    let stored = db
        .load_all_bank_questions()
        .await
        .unwrap()
        .into_values()
        .next()
        .unwrap();
    assert_eq!(stored.correct_answers, vec!["A".to_string()]);
    assert!(stored.uploaded);
    assert!(!stored.answers.is_empty());
}

#[tokio::test]
async fn generate_uses_local_bank_only_and_never_queries_remote_qa() {
    let root = root();
    let service = service_test(root.clone());
    ready(&service);

    // 本地题库中 q1 已有确定答案，generate 应直接确认而不请求远端题库。
    {
        let db = service.get_qa_db().await.unwrap();
        db.upsert_server_question(
            Some("42"),
            "99",
            "q1",
            "single",
            "2+2?",
            Some(&[crate::uooc::quiz::qa::QaUploadOption {
                id: "a".into(),
                text: "4".into(),
            }]),
            &[],
            &["a".into()],
            &vec![0.0f32; crate::uooc::quiz::qa::EMBEDDING_DIMENSIONS],
        )
        .await
        .unwrap();
    }

    let seen = Arc::new(Mutex::new(Vec::new()));
    let observed = seen.clone();
    let server = Server::bytes(move |request| {
        observed.lock().unwrap().push((
            request.path.clone(),
            request.method.clone(),
            request.body.clone(),
        ));
        if request.path.ends_with("/chat/completions") {
            return json_response(completion("b"));
        }
        // 远端题库若能访问则返回 q1 的错误答案，用请求路径断言其从未被调用。
        if request.path.starts_with("/api/courses/") || request.path.starts_with("/api/tasks/") {
            return json_response(json!({"questions": [{
                "questionId": "q1",
                "type": "single",
                "stem": "2+2?",
                "options": [{"id": "a", "text": "4"}, {"id": "b", "text": "5"}],
                "answers": [{"values": ["b"], "isCorrect": true}]
            }]}));
        }
        json_response(json!({}))
    });
    set_ai(&service, &server.base, "test-ai-key");
    service.change(|s| s.settings.qa_server_url = server.base.clone());

    let mut questions = protocol::parse(
        HTML,
        &"https://www.uooc.net.cn/exam/99".parse().unwrap(),
        "99",
    )
    .unwrap()
    .questions;
    questions.push(Question {
        id: "q2".into(),
        text: "3+3?".into(),
        kind: Kind::Single,
        options: vec![
            OptionItem { id: "a".into(), text: "5".into() },
            OptionItem { id: "b".into(), text: "6".into() },
        ],
        blanks: 0,
        images: vec![],
        question_type_code: None,
    });
    service.change(|s| {
        s.quizzes.insert(
            "7/42".into(),
            QuizState {
                account_id: "7".into(),
                cid: "42".into(),
                task_id: "99".into(),
                resource_id: "21".into(),
                mode: Mode::Approval,
                questions,
                ..QuizState::default()
            },
        );
    });
    service
        .quiz_action("42".into(), 0, Action::Generate)
        .await
        .unwrap();
    wait_finished(&service).await;

    let q = service.snapshot().quizzes["7/42"].clone();
    assert_eq!(q.answers.get("q1").map(Vec::as_slice), Some(&["a".to_string()][..]));
    let paths = seen.lock().unwrap();
    assert!(
        paths
            .iter()
            .all(|(path, _, _)| !path.starts_with("/api/courses/") && !path.starts_with("/api/tasks/")),
        "generate 不应请求远端题库: {paths:?}"
    );
    let ai_body = paths
        .iter()
        .find(|(path, _, _)| path.ends_with("/chat/completions"))
        .map(|(_, _, body)| body.clone())
        .expect("AI 应当被调用");
    // 解析 AI 请求体，从消息文本中提取模型输入的 questions 数组进行结构化断言。
    let request: Value = serde_json::from_str(&ai_body).expect("AI 请求体应为合法 JSON");
    let content_texts = request["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|m| match &m["content"] {
            Value::String(s) => vec![s.clone()],
            Value::Array(parts) => parts
                .iter()
                .filter_map(|p| p["text"].as_str().map(str::to_string))
                .collect(),
            _ => vec![],
        })
        .collect::<Vec<_>>();
    let model_input = content_texts
        .iter()
        .find_map(|content| {
            let start = content.find("{\n  \"questions\"")?;
            serde_json::from_str::<Value>(&content[start..]).ok()
        })
        .expect("AI 请求应包含 questions 模型输入");
    let sent_questions = model_input["questions"]
        .as_array()
        .expect("模型输入应包含 questions 数组");
    let sent_ids: Vec<&str> = sent_questions
        .iter()
        .filter_map(|q| q["id"].as_str())
        .collect();
    assert!(!sent_ids.contains(&"q1"), "q1 不应发给 AI: {sent_ids:?}");
    assert!(sent_ids.contains(&"q2"), "q2 应发给 AI: {sent_ids:?}");
    drop(paths);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn match_qa_uses_local_bank_only_and_never_queries_remote_qa() {
    let root = root();
    let service = service_test(root.clone());
    ready(&service);

    // 本地题库中 q1 已有确定答案 a，match_qa 应只用它，不请求远端题库。
    {
        let db = service.get_qa_db().await.unwrap();
        db.upsert_server_question(
            Some("42"),
            "99",
            "q1",
            "single",
            "2+2?",
            Some(&[crate::uooc::quiz::qa::QaUploadOption {
                id: "a".into(),
                text: "4".into(),
            }]),
            &[],
            &["a".into()],
            &vec![0.0f32; crate::uooc::quiz::qa::EMBEDDING_DIMENSIONS],
        )
        .await
        .unwrap();
    }

    let seen = Arc::new(Mutex::new(Vec::new()));
    let observed = seen.clone();
    let server = Server::bytes(move |request| {
        observed.lock().unwrap().push((
            request.path.clone(),
            request.method.clone(),
            request.body.clone(),
        ));
        // 远端题库若能访问则返回 q1 的错误答案，用请求路径断言其从未被调用。
        if request.path.starts_with("/api/courses/") || request.path.starts_with("/api/tasks/") {
            return json_response(json!({"questions": [{
                "questionId": "q1",
                "type": "single",
                "stem": "2+2?",
                "options": [{"id": "a", "text": "4"}, {"id": "b", "text": "5"}],
                "answers": [{"values": ["b"], "isCorrect": true}]
            }]}));
        }
        json_response(json!({}))
    });
    service.change(|s| s.settings.qa_server_url = server.base.clone());

    let mut questions = protocol::parse(
        HTML,
        &"https://www.uooc.net.cn/exam/99".parse().unwrap(),
        "99",
    )
    .unwrap()
    .questions;
    questions.push(Question {
        id: "q2".into(),
        text: "3+3?".into(),
        kind: Kind::Single,
        options: vec![
            OptionItem { id: "a".into(), text: "5".into() },
            OptionItem { id: "b".into(), text: "6".into() },
        ],
        blanks: 0,
        images: vec![],
        question_type_code: None,
    });
    service.change(|s| {
        s.quizzes.insert(
            "7/42".into(),
            QuizState {
                account_id: "7".into(),
                cid: "42".into(),
                task_id: "99".into(),
                resource_id: "21".into(),
                mode: Mode::Approval,
                questions,
                ..QuizState::default()
            },
        );
    });
    service
        .quiz_action("42".into(), 0, Action::MatchQa)
        .await
        .unwrap();
    wait_finished(&service).await;

    let q = service.snapshot().quizzes["7/42"].clone();
    assert_eq!(q.answers.get("q1").map(Vec::as_slice), Some(&["a".to_string()][..]));
    assert_eq!(q.stage, Stage::AwaitingApproval);
    assert!(q.message.contains("本地题库命中 1 道题目"), "message: {}", q.message);
    let paths = seen.lock().unwrap();
    assert!(
        paths
            .iter()
            .all(|(path, _, _)| !path.starts_with("/api/courses/") && !path.starts_with("/api/tasks/")),
        "match_qa 不应请求远端题库: {paths:?}"
    );
    drop(paths);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn legacy_match_paper_qa_uses_local_bank_only_and_never_queries_remote_qa() {
    let root = root();
    let service = service_test(root.clone());
    ready(&service);

    // 本地题库存有 stem 相同但 question_id 不同的题目（向量命中），
    // 这样 legacy 匹配必须走向量检索分支，才能覆盖远端查询。
    {
        let db = service.get_qa_db().await.unwrap();
        db.upsert_server_question(
            Some("42"),
            "99",
            "bank-q1",
            "single",
            "2+2?",
            Some(&[
                crate::uooc::quiz::qa::QaUploadOption { id: "a".into(), text: "4".into() },
                crate::uooc::quiz::qa::QaUploadOption { id: "b".into(), text: "5".into() },
            ]),
            &[],
            &["a".into()],
            &crate::uooc::quiz::qa::compute_local_embedding(&crate::uooc::quiz::qa::build_embedding_text(
                Some("2+2?"),
                Some(&[
                    crate::uooc::quiz::qa::QaUploadOption { id: "a".into(), text: "4".into() },
                    crate::uooc::quiz::qa::QaUploadOption { id: "b".into(), text: "5".into() },
                ]),
            )),
        )
        .await
        .unwrap();
    }

    let seen = Arc::new(Mutex::new(Vec::new()));
    let observed = seen.clone();
    let server = Server::bytes(move |request| {
        observed.lock().unwrap().push(request.path.clone());
        if request.path.starts_with("/api/questions/search") {
            // 远端返回高相似度陷阱答案 b，若被调用会覆盖本地答案 a。
            return json_response(json!({"results": [{
                "questionId": "remote-q1",
                "stem": "2+2?",
                "type": "single",
                "similarity": 0.99,
                "options": [{"id": "a", "text": "4"}, {"id": "b", "text": "5"}],
                "answers": ["b"]
            }]}));
        }
        json_response(json!({}))
    });
    service.change(|s| s.settings.qa_server_url = server.base.clone());

    let questions = protocol::parse(
        HTML,
        &"https://www.uooc.net.cn/exam/99".parse().unwrap(),
        "99",
    )
    .unwrap()
    .questions;
    let (answers, _reviews) = service.match_paper_qa(questions).await.unwrap();

    assert_eq!(
        answers.get("q1").map(Vec::as_slice),
        Some(&["a".to_string()][..]),
        "本地题库的正确答案必须胜过远端陷阱答案"
    );
    let paths = seen.lock().unwrap();
    assert!(
        paths.iter().all(|p| !p.contains("/api/questions/search")),
        "match_paper_qa 不应查询远端题库: {paths:?}"
    );
    drop(paths);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn prepare_course_bank_collects_wrong_options_from_freshly_landed_question() {
    let root = root();
    let service = service_test(root.clone());
    let server = Server::bytes(move |request| {
        if request.path.starts_with("/api/courses/42/tasks/") {
            return json_response(json!({"questions": [{
                "questionId": "fresh-q1",
                "type": "single",
                "stem": "Which is correct?",
                "options": [{"id": "a", "text": "Yes"}, {"id": "b", "text": "No"}],
                "answers": [
                    {"values": ["a"], "isCorrect": true},
                    {"values": ["b"], "isCorrect": false}
                ]
            }]}));
        }
        if request.path.starts_with("/api/tasks/") {
            return json_response(json!({"questions": []}));
        }
        json_response(json!({"taskGroups": [{"tid": "t1"}]}))
    });
    let db = service.get_qa_db().await.unwrap();
    let questions = vec![Question {
        id: "fresh-q1".into(),
        text: "Which is correct?".into(),
        kind: Kind::Single,
        options: vec![
            OptionItem { id: "a".into(), text: "Yes".into() },
            OptionItem { id: "b".into(), text: "No".into() },
        ],
        blanks: 0,
        images: vec![],
        question_type_code: None,
    }];
    let result = crate::uooc::quiz::prematch::prepare_course_bank(
        &db,
        &server.base,
        None,
        "42",
        &questions,
        None,
    )
    .await
    .unwrap();

    assert_eq!(result.answers.get("fresh-q1").map(Vec::as_slice), Some(&["a".to_string()][..]));
    assert_eq!(
        result.wrong_options.get("fresh-q1").map(Vec::as_slice),
        Some(&["b".to_string()][..]),
        "刚落库的题目应保留错误选项供 AI 排除: {:?}",
        result.wrong_options
    );
    std::fs::remove_dir_all(root).unwrap();
}

/// 已通过（已提交）的测验不能再编辑答案或重复提交。
#[tokio::test]
async fn passed_quiz_rejects_edit_and_resubmit() {
    let root = root();
    let service = service_test(root.clone());
    ready(&service);
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let recorded = seen.clone();
    let server = Server::bytes(move |request| {
        recorded.lock().unwrap().push(format!("{} {}", request.method, request.path));
        json_response(ok(json!({})))
    });
    *service.client.write().unwrap() = Arc::new(
        Client::with_base(crate::uooc::session::load(None).unwrap(), &server.base).unwrap(),
    );
    service.change(|s| {
        s.progress.insert("42".into(), crate::uooc::progress::ProgressEntry {
            data: Some(crate::uooc::progress::CourseProgress {
                test: crate::uooc::progress::Metric { weight: Some(20.0), ..Default::default() },
                ..Default::default()
            }),
            ..Default::default()
        });
        s.quizzes.insert("7/42".into(), QuizState {
            account_id: "7".into(),
            cid: "42".into(),
            task_id: "99".into(),
            stage: Stage::Passed,
            answers: Answers::from([("q1".into(), vec!["a".into()])]),
            ..QuizState::default()
        });
    });
    let q = service.snapshot().quizzes["7/42"].clone();
    let edit = service.quiz_edit("42".into(), q.revision, q.answers.clone());
    assert!(edit.is_err(), "已通过测验不得编辑答案");
    assert!(edit.unwrap_err().contains("已完成"));
    let submit = service.quiz_action("42".into(), q.revision, Action::Submit).await;
    assert!(submit.is_err(), "已通过测验不得重复提交");
    assert!(submit.unwrap_err().contains("已完成"));
    assert!(
        seen.lock().unwrap().iter().all(|p| !p.contains("commit") && !p.contains("exam/save")),
        "拒绝时不应访问官网提交/草稿接口"
    );
    std::fs::remove_dir_all(root).unwrap();
}

/// 官方 /exam/view 再次返回空答案时，不能覆盖本地已保存的作答快照。
#[tokio::test]
async fn fetch_completed_quiz_preserves_snapshot_answers_when_view_is_empty() {
    let root = root();
    let service = service_test(root.clone());
    ready(&service);
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let recorded = seen.clone();
    let server = Server::bytes(move |request| {
        recorded.lock().unwrap().push(request.path.clone());
        if request.path.starts_with("/exam/taskInfo") {
            return json_response(ok(json!({"title": "已完成测验", "status": 2})));
        }
        if request.path.starts_with("/home/learn/getCatalogList") {
            return json_response(ok(json!([{"id":1,"name":"章节","children":[
                {"id":11,"name":"测验","task_id":99,"finished":1,"icon_list":[{"id":501,"type":80}]}
            ]}])));
        }
        if request.path.starts_with("/exam/view") {
            return json_response(json!({"code":1,"data":{
                "questions":[
                    {"id":1001,"type":"10","question":"单选一",
                     "options_app":[{"key":"A","value":"选项一"},{"key":"B","value":"选项二"},{"key":"C","value":"选项三"}],
                     "answer":[],"student_answer":[],"grade_score":"0.00","score":"10.00"},
                    {"id":1002,"type":"10","question":"单选二",
                     "options_app":[{"key":"A","value":"甲"},{"key":"B","value":"乙"}],
                     "answer":["B"],"student_answer":[],"grade_score":"10.00","score":"10.00"}
                ]
            }}));
        }
        if request.path.starts_with("/exam/getTaskPaper") {
            return json_response(ok(json!({"code":1,"data":{"questions":[]}})));
        }
        json_response(ok(json!({})))
    });
    *service.client.write().unwrap() = Arc::new(
        Client::with_base(crate::uooc::session::load(None).unwrap(), &server.base).unwrap(),
    );
    let existing_questions = vec![
        Question {
            id: "1001".into(),
            text: "单选一".into(),
            kind: Kind::Single,
            options: vec![
                OptionItem { id: "A".into(), text: "选项一".into() },
                OptionItem { id: "B".into(), text: "选项二".into() },
                OptionItem { id: "C".into(), text: "选项三".into() },
            ],
            blanks: 0,
            images: vec![],
            question_type_code: None,
        },
        Question {
            id: "1002".into(),
            text: "单选二".into(),
            kind: Kind::Single,
            options: vec![
                OptionItem { id: "A".into(), text: "甲".into() },
                OptionItem { id: "B".into(), text: "乙".into() },
            ],
            blanks: 0,
            images: vec![],
            question_type_code: None,
        },
    ];
    service.change(|s| {
        s.quizzes.insert("7/42".into(), QuizState {
            account_id: "7".into(),
            cid: "42".into(),
            task_id: "99".into(),
            stage: Stage::Passed,
            questions: existing_questions.clone(),
            answers: Answers::from([
                ("1001".into(), vec!["A".into()]),
                ("1002".into(), vec!["B".into()]),
            ]),
            student_answers: Answers::from([
                ("1001".into(), vec!["A".into()]),
                ("1002".into(), vec!["B".into()]),
            ]),
            ..QuizState::default()
        });
    });
    service.get_qa_db().await.unwrap().save_submitted_paper(
        &crate::uooc::quiz::qa::SubmittedPaperRecord {
            cid: "42".into(),
            tid: "99".into(),
            task_title: None,
            questions: existing_questions,
            answers: Answers::from([
                ("1001".into(), vec!["A".into()]),
                ("1002".into(), vec!["B".into()]),
            ]),
            submitted_at_ms: 1,
        },
    ).await.unwrap();

    service.fetch_completed_quiz("42", Some("99"), None).await.unwrap();
    let q = service.snapshot().quizzes["7/42"].clone();
    assert_eq!(q.answers.get("1001"), Some(&vec!["A".into()]), "官网空答案不得抹掉本地快照作答");
    assert_eq!(q.answers.get("1002"), Some(&vec!["B".into()]));
    assert_eq!(q.student_answers.get("1001"), Some(&vec!["A".into()]));
    assert_eq!(q.correct_answers.get("1002"), Some(&vec!["B".into()]));
    assert_eq!(q.wrong_answers.get("1001"), Some(&vec!["A".into()]));
    std::fs::remove_dir_all(root).unwrap();
}
