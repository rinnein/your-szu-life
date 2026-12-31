use super::resources::list_available_resources;
use super::service::UnifiedSzuMcpService;

#[test]
fn test_resources_uris_and_metadata() {
    let resources = list_available_resources();
    assert!(!resources.is_empty(), "必须公开至少一个 MCP 资源");

    for res in &resources {
        assert!(
            res.uri.starts_with("your-szu-life://data/"),
            "资源 URI 必须以 your-szu-life://data/ 开头，实际为: {}",
            res.uri
        );
        assert!(!res.name.is_empty(), "资源名称不能为空");
        assert!(res.title.is_some(), "资源标题不能为空: {}", res.name);
        assert!(res.description.is_some(), "资源描述不能为空: {}", res.name);
        assert_eq!(
            res.mime_type.as_deref(),
            Some("application/json"),
            "数据资源 MIME 类型必须为 application/json"
        );
    }

    let uris: Vec<&str> = resources.iter().map(|r| r.uri.as_str()).collect();
    assert!(uris.contains(&"your-szu-life://data/auth/profile"));
    assert!(uris.contains(&"your-szu-life://data/network/status"));
    assert!(uris.contains(&"your-szu-life://data/electricity/status"));
    assert!(uris.contains(&"your-szu-life://data/enrollment/timetable"));
    let timetable = resources
        .iter()
        .find(|r| r.uri == "your-szu-life://data/enrollment/timetable")
        .unwrap();
    assert!(timetable
        .description
        .as_deref()
        .is_some_and(|d| d.contains("不访问学校接口") && d.contains("不触发选课状态同步或持久化写入")));
    assert!(uris.contains(&"your-szu-life://data/enrollment/grades"));
    assert!(uris.contains(&"your-szu-life://data/enrollment/training-plan"));
    let training_plan = resources
        .iter()
        .find(|resource| resource.uri == "your-szu-life://data/enrollment/training-plan")
        .unwrap();
    assert!(training_plan
        .description
        .as_deref()
        .is_some_and(|description| description.contains("缓存") && description.contains("不访问学校")));
    assert!(uris.contains(&"your-szu-life://data/enrollment/exams"));
    assert!(uris.contains(&"your-szu-life://data/evaluation/pending"));
    assert!(uris.contains(&"your-szu-life://data/uooc/courses"));
    assert!(uris.contains(&"your-szu-life://data/uooc/exam-buffer"));
    assert!(uris.contains(&"your-szu-life://data/oj/contests"));
    assert!(uris.contains(&"your-szu-life://data/todos"));
    assert!(uris.contains(&"your-szu-life://data/todos/notification-settings"));
    assert!(uris.contains(&"your-szu-life://data/notification/settings"));
    assert!(uris.contains(&"your-szu-life://data/app/announcements"));
    assert!(uris.contains(&"your-szu-life://data/app/update"));
    assert!(uris.contains(&"your-szu-life://data/network/proxy"));
    assert!(uris.contains(&"your-szu-life://data/settings/snapshot"));
    assert!(uris.contains(&"your-szu-life://data/onboarding/status"));
    assert!(uris.contains(&"your-szu-life://data/app/integration"));
    assert!(uris.contains(&"your-szu-life://data/mesh/status"));
    assert!(uris.contains(&"your-szu-life://data/mesh/devices"));
    assert!(uris.contains(&"your-szu-life://data/mesh/campus-access"));
    assert!(uris.contains(&"your-szu-life://data/sync/status"));
    assert!(uris.contains(&"your-szu-life://data/sync/items"));
}

#[test]
fn test_all_tools_registered() {
    let router = UnifiedSzuMcpService::all_tools();
    let tools = router.list_all();

    let tool_names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();

    // 1. Auth 模块工具
    assert!(tool_names.contains(&"auth_get_status"));
    assert!(tool_names.contains(&"auth_get_profile"));
    assert!(tool_names.contains(&"auth_refresh_session"));

    // 2. 校园网模块工具
    assert!(tool_names.contains(&"network_get_overview"));
    assert!(tool_names.contains(&"network_trigger_dorm_login"));
    assert!(tool_names.contains(&"network_logout"));
    assert!(tool_names.contains(&"network_apply_staff_login"));

    // 3. 校园支付与电费模块工具
    assert!(tool_names.contains(&"electricity_query_balance"));
    assert!(tool_names.contains(&"electricity_get_recharges"));
    assert!(tool_names.contains(&"electricity_get_options"));
    assert!(tool_names.contains(&"electricity_get_settings"));

    // 4. 选课与教务模块工具
    assert!(tool_names.contains(&"enrollment_get_snapshot"));
    assert!(tool_names.contains(&"enrollment_get_selected_courses"));
    assert!(tool_names.contains(&"enrollment_search_courses"));
    let training_plan = tools.iter().find(|tool| tool.name == "enrollment_get_training_plan").unwrap();
    assert!(training_plan.output_schema.as_ref().unwrap()["properties"]["modules"].is_object());
    let reviews = tools.iter().find(|tool| tool.name == "enrollment_set_course_reviews").unwrap();
    for field in ["scope", "batch", "updates"] {
        assert!(reviews.input_schema["properties"][field]["description"].is_string());
    }
    let order = tools.iter().find(|tool| tool.name == "enrollment_set_course_order").unwrap();
    for field in ["scope", "batch", "entries"] {
        assert!(order.input_schema["properties"][field]["description"].is_string());
    }
    assert!(tool_names.contains(&"enrollment_get_grades"));
    assert!(tool_names.contains(&"enrollment_get_academic_record"));
    assert!(tool_names.contains(&"enrollment_get_academic_progress"));
    assert!(tool_names.contains(&"enrollment_get_exams"));
    assert!(tool_names.contains(&"evaluation_list_pending"));
    assert!(tool_names.contains(&"evaluation_run"));

    let search_courses = tools
        .iter()
        .find(|tool| tool.name == "enrollment_search_courses")
        .unwrap();
    assert!(search_courses
        .description
        .as_deref()
        .is_some_and(|d| d.contains("访问学校选课接口") && d.contains("cache_only")));
    for name in ["enrollment_search_courses", "enrollment_get_selected_courses"] {
        let tool = tools.iter().find(|tool| tool.name == name).unwrap();
        assert!(tool.description.as_deref().is_some_and(|description| {
            description.contains("复用同账号设备的会话") && description.contains("不发起新登录")
        }));
    }
    assert!(search_courses.input_schema["properties"]["cache_only"]["description"]
        .as_str()
        .is_some_and(|d| d.contains("缓存")));
    let catalog = search_courses.output_schema.as_ref().unwrap();
    assert!(catalog["properties"]["studentCampus"].is_object());
    assert!(catalog["properties"]["courses"].is_object());
    let get_grades = tools
        .iter()
        .find(|tool| tool.name == "enrollment_get_grades")
        .unwrap();
    assert!(get_grades.input_schema["properties"]["term"]["description"]
        .as_str()
        .is_some_and(|d| d.contains("学期")));

    // 5. UOOC 模块工具
    assert!(tool_names.contains(&"uooc_get_courses"));
    assert!(tool_names.contains(&"uooc_refresh_progress"));
    assert!(tool_names.contains(&"uooc_checkin"));
    assert!(tool_names.contains(&"uooc_list_quizzes_and_exams"));
    assert!(tool_names.contains(&"uooc_search_qa_bank"));
    assert!(tool_names.contains(&"uooc_prepare_qa"));
    assert!(tool_names.contains(&"uooc_solve_question_with_ai"));
    assert!(tool_names.contains(&"uooc_get_exam_paper"));
    assert!(tool_names.contains(&"uooc_match_paper_qa"));
    assert!(tool_names.contains(&"uooc_get_local_bank_questions"));
    assert!(tool_names.contains(&"uooc_propose_exam_answers"));
    assert!(tool_names.contains(&"uooc_get_exam_answer_buffer"));
    assert!(tool_names.contains(&"uooc_clear_exam_answer_buffer"));

    // 6. OJ 模块工具
    assert!(tool_names.contains(&"oj_get_snapshot"));
    assert!(tool_names.contains(&"oj_get_contests_and_groups"));
    assert!(tool_names.contains(&"oj_get_paper"));
    assert!(tool_names.contains(&"oj_get_records"));
    assert!(tool_names.contains(&"oj_get_result"));
    assert!(tool_names.contains(&"oj_submit_code"));
    assert!(tool_names.contains(&"oj_save_review"));
    assert!(tool_names.contains(&"oj_save_review_comment"));
    assert!(tool_names.contains(&"oj_export_contest_grades"));

    let save_review = tools
        .iter()
        .find(|tool| tool.name == "oj_save_review")
        .unwrap();
    let required = save_review.input_schema["required"].as_array().unwrap();
    assert!(!required.iter().any(|field| field == "scores"));

    // 7. OCR 模块工具
    assert!(tool_names.contains(&"ocr_recognize_image"));
    assert!(tool_names.contains(&"ocr_get_status"));

    // 8. 向量模型模块工具
    assert!(tool_names.contains(&"embedding_get_vector"));
    assert!(tool_names.contains(&"embedding_get_status"));

    // 9. 公共内容模块工具
    assert!(tool_names.contains(&"app_get_announcements"));
    assert!(tool_names.contains(&"app_check_update"));
    assert!(tool_names.contains(&"app_set_update_channel"));

    // 10. 设置与安全模块工具
    assert!(tool_names.contains(&"settings_get_snapshot"));
    assert!(tool_names.contains(&"settings_get_storage_status"));

    // 11. 全局 UI 页面直达工具
    assert!(tool_names.contains(&"open_page"));

    // 12. 全局网络代理
    assert!(tool_names.contains(&"netproxy_get_settings"));
    assert!(tool_names.contains(&"netproxy_set_settings"));
    assert!(tool_names.contains(&"netproxy_test_proxy"));

    // 13. 初始化设置进度
    assert!(tool_names.contains(&"onboarding_get_status"));

    // 14. 外部集成状态（WorkBuddy 等）
    assert!(tool_names.contains(&"integration_get_status"));

    // 14. 待办聚合与截止提醒
    assert!(tool_names.contains(&"todos_list"));
    assert!(tool_names.contains(&"todos_get_settings"));
    assert!(tool_names.contains(&"todos_set_settings"));

    // 15. 设备自组网与设置同步
    assert!(tool_names.contains(&"mesh_get_status"));
    assert!(tool_names.contains(&"mesh_list_devices"));
    assert!(tool_names.contains(&"mesh_get_campus_access"));
    assert!(tool_names.contains(&"sync_get_status"));
    assert!(tool_names.contains(&"sync_list_items"));

    // 验证每个工具都有描述且参数 schema 合法
    for tool in &tools {
        assert!(
            tool.description.is_some(),
            "工具 {} 必须提供中文功能描述",
            tool.name
        );
    }
}

#[tokio::test]
async fn test_tcp_listener_from_std_in_async_context() {
    let std_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind std listener");
    std_listener.set_nonblocking(true).expect("set nonblocking");
    let tokio_listener = tokio::net::TcpListener::from_std(std_listener);
    assert!(
        tokio_listener.is_ok(),
        "在 Tokio 上下文中将 std listener 转为 tokio listener 必须成功"
    );
}

#[test]
fn test_mcp_server_stop_resets_status() {
    let _ = super::stop_mcp_server();
    let status = super::get_mcp_server_status();
    assert!(!status.running, "停止服务后 running 必须为 false");
    assert!(!status.enabled, "停止服务后 enabled 必须为 false");
    assert!(status.port.is_none(), "停止服务后端口必须释放为 None");
    assert!(status.endpoint.is_none(), "停止服务后端点必须为 None");
}

#[test]
fn test_mcp_image_registry_and_markdown_rewrite() {
    use super::images;
    images::set_http_base(53901);
    let token = images::register("data:image/png;base64,AAAA".to_string());
    assert_eq!(images::lookup(&token).as_deref(), Some("data:image/png;base64,AAAA"));
    assert_eq!(images::lookup("invalid-token"), None);
    let url = images::proxy_url("#<pic-1>");
    assert!(url.starts_with("http://127.0.0.1:53901/image/"));
    let rewritten = images::rewrite_markdown_images("前 ![图](#<pic-1>) 后");
    assert!(rewritten.contains("http://127.0.0.1:53901/image/"));
    assert!(rewritten.starts_with("前 ![图]("));
    assert!(rewritten.ends_with(" 后"));
    images::clear_http_base();
    assert_eq!(images::proxy_url("#<pic-1>"), "#<pic-1>");
}

#[test]
fn test_mcp_answer_buffer_incremental_merge_and_clear() {
    use super::answer_buffer;
    let cid = "test_cid";
    let tid = "test_tid";
    assert!(answer_buffer::clear(cid, tid) == false);
    let first = szu_uooc::uooc::quiz::model::Review {
        question_id: "q1".into(),
        answers: vec!["B".into()],
        probabilities: Default::default(),
        message: "理由一".into(),
    };
    let (rev1, changes1, _) = answer_buffer::propose(
        cid,
        tid,
        [("q1".to_string(), vec!["B".to_string()])].into(),
        vec![first.clone()],
        false,
    );
    assert_eq!(rev1, 1);
    assert_eq!(changes1.len(), 1);
    let (rev2, changes2, _) = answer_buffer::propose(
        cid,
        tid,
        [("q2".to_string(), vec!["A".to_string()])].into(),
        vec![],
        false,
    );
    assert_eq!(rev2, 2);
    assert_eq!(changes2.len(), 1);
    let snap = answer_buffer::get(cid, tid).unwrap();
    assert_eq!(snap.revision, 2);
    assert_eq!(snap.answers.len(), 2);
    assert!(snap.reviews.contains(&first));
    let (rev3, _, _) = answer_buffer::propose(
        cid,
        tid,
        [("q3".to_string(), vec!["C".to_string()])].into(),
        vec![],
        true,
    );
    assert_eq!(rev3, 3);
    assert_eq!(answer_buffer::get(cid, tid).unwrap().answers.len(), 1);
    assert!(answer_buffer::clear(cid, tid));
    assert!(answer_buffer::get(cid, tid).is_none());
}

#[test]
fn test_mcp_image_host_allowlist() {
    use axum::http::HeaderMap;
    let mut headers = HeaderMap::new();
    assert!(!super::is_allowed_host(&headers));
    headers.insert("host", "127.0.0.1:53901".parse().unwrap());
    assert!(super::is_allowed_host(&headers));
    headers.insert("host", "localhost:53901".parse().unwrap());
    assert!(super::is_allowed_host(&headers));
    headers.insert("host", "evil.example:53901".parse().unwrap());
    assert!(!super::is_allowed_host(&headers));
}

#[tokio::test]
async fn test_mcp_image_registry_resolves_registered_data_uri() {
    use base64::Engine;
    const PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
    let source = format!("data:image/png;base64,{PNG_B64}");
    let token = super::images::register(source.clone());
    assert_eq!(super::images::lookup(&token).as_deref(), Some(source.as_str()));
    assert_eq!(super::images::lookup("not-a-real-token"), None);
    let raw = base64::engine::general_purpose::STANDARD
        .decode(PNG_B64)
        .unwrap();
    assert_eq!(raw.len(), 70);
}
