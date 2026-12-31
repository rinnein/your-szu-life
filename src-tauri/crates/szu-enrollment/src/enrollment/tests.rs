use super::{
    cache::Cache,
    captcha,
    model::*,
    protocol::{self, Failure},
    session,
};
use serde_json::json;
fn task() -> Task {
    Task {
        id: "t".into(),
        course: Course {
            id: "new".into(),
            ..Default::default()
        },
        old_course: Some(Course {
            id: "old".into(),
            ..Default::default()
        }),
        threshold: 2,
        group: None,
        priority: 0,
        gear: Gear::Ultra,
        failures: 0,
        attempts: 0,
        phase: Phase::Selecting,
        message: String::new(),
        next_at: 0,
        started_at: None,
        enabled: true,
        pending: None,
        one_shot: false,
        goal_observed: false,
    }
}
fn pending(t: &mut Task, phase: Phase, dropping: bool) {
    t.phase = phase;
    let sent_at = super::now_ms();
    t.pending = Some(PendingWrite {
        class_id: if phase == Phase::Selecting {
            "new"
        } else {
            "old"
        }
        .into(),
        dropping,
        phase,
        sent_at,
        accepted: true,
    });
}

#[test]
fn process_results_are_attributed_only_to_one_unobserved_accepted_write() {
    let pending_course = Course {
        id: "direct".into(),
        ..Default::default()
    };
    let mut snapshot = Snapshot::default();
    snapshot.plan.pending = Some(super::plan::Change {
        course: pending_course.clone(),
        drop: false,
    });
    snapshot.plan.pending_accepted = true;
    assert_eq!(
        super::process_target(&snapshot, &[]),
        Some(super::ProcessTarget::Plan)
    );
    assert_eq!(
        super::process_target(&snapshot, &[pending_course]),
        None,
        "a visible selection result supersedes the process endpoint"
    );

    let mut pending_task = task();
    pending(&mut pending_task, Phase::Selecting, false);
    pending_task.pending.as_mut().unwrap().accepted = false;
    snapshot.tasks.push(pending_task);
    assert_eq!(
        super::process_target(&snapshot, &[]),
        None,
        "an uncertain second write makes the process response ambiguous"
    );
    snapshot.tasks[0].pending.as_mut().unwrap().accepted = true;
    assert_eq!(
        super::process_target(&snapshot, &[]),
        None,
        "the uncorrelated process response must not be assigned to two writes"
    );
}

#[test]
fn manually_selected_batches_are_preserved_only_while_available_for_the_term() {
    let snapshot = Snapshot {
        manual_batch: true,
        context: Context {
            student: "student".into(),
            term: "term-1".into(),
            batch: "preselect-1".into(),
            campus: "campus".into(),
        },
        ..Default::default()
    };
    let available = json!({
        "code": "preselect-1",
        "schoolTerm": "term-1",
        "typeCode": "01"
    });
    assert_eq!(
        super::manual_batch_row(&snapshot, "student", &[available.clone()]),
        Some(&available)
    );
    assert!(super::manual_batch_row(&snapshot, "other", &[available.clone()]).is_none());

    let other_term = json!({
        "code": "preselect-1",
        "schoolTerm": "term-2",
        "typeCode": "01"
    });
    assert!(super::manual_batch_row(&snapshot, "student", &[other_term]).is_none());

    let missing_term = json!({"code": "preselect-1", "typeCode": "01"});
    assert!(super::manual_batch_row(&snapshot, "student", &[missing_term]).is_none());

    let mut unknown_term = snapshot;
    unknown_term.context.term.clear();
    assert!(super::manual_batch_row(&unknown_term, "student", &[available]).is_none());
}

#[test]
fn historical_manual_batches_skip_selected_result_reconciliation() {
    let historical = Snapshot {
        manual_batch: true,
        closed: true,
        ..Default::default()
    };
    assert!(super::manual_batch_read_only(&historical));
    assert!(super::ensure_batch_writable(&historical).is_err());

    let active_manual = Snapshot {
        manual_batch: true,
        closed: false,
        admission: Admission::Ready,
        ..Default::default()
    };
    assert!(!super::manual_batch_read_only(&active_manual));
    assert!(super::ensure_batch_writable(&active_manual).is_ok());

    let closed_current = Snapshot {
        manual_batch: false,
        closed: true,
        admission: Admission::Ready,
        ..Default::default()
    };
    assert!(!super::manual_batch_read_only(&closed_current));
    assert!(super::ensure_batch_writable(&closed_current).is_ok());
}

#[test]
fn only_recent_verified_admission_can_skip_a_duplicate_check() {
    let now = std::time::Instant::now();
    let mut state = Snapshot {
        authentication: Authentication::Authenticated,
        admission: Admission::Ready,
        ..Default::default()
    };
    assert!(super::admission_is_recent(&state, Some(now), now));
    assert!(!super::admission_is_recent(&state, None, now));
    assert!(!super::admission_is_recent(
        &state,
        Some(now),
        now + super::RECENT_ADMISSION,
    ));
    state.admission = Admission::Unchecked;
    assert!(!super::admission_is_recent(&state, Some(now), now));
    state.admission = Admission::Restricted;
    assert!(!super::admission_is_recent(&state, Some(now), now));
}

#[test]
fn resume_after_auth_is_bound_to_its_account() {
    let resume = super::ResumeAfterAuth::default();
    resume.mark("student-a");

    assert!(resume.is_for("student-a"));
    assert!(!resume.is_for("student-b"));
    assert!(!resume.take_for("student-b"));
    assert!(resume.is_for("student-a"));
    assert!(resume.take_for("student-a"));
    assert!(!resume.is_for("student-a"));
}

#[test]
fn query_results_require_the_captured_account_mode_and_context() {
    let context = Context {
        student: "student-a".into(),
        term: "term".into(),
        batch: "batch".into(),
        campus: "01".into(),
    };
    let state = Snapshot {
        mode: Mode::Campus,
        context: context.clone(),
        ..Default::default()
    };
    assert!(super::query_scope_current(
        &state,
        &context,
        Mode::Campus,
        "student-a"
    ));
    assert!(!super::query_scope_current(
        &state,
        &context,
        Mode::Campus,
        "student-b"
    ));

    let mut changed = state.clone();
    changed.context.batch = "other-batch".into();
    assert!(!super::query_scope_current(
        &changed,
        &context,
        Mode::Campus,
        "student-a"
    ));
    changed = state;
    changed.mode = Mode::Webvpn;
    assert!(!super::query_scope_current(
        &changed,
        &context,
        Mode::Campus,
        "student-a"
    ));
}

#[test]
fn unresolved_plan_write_blocks_switching_from_a_writable_batch() {
    let pending = super::plan::Change {
        course: Course {
            id: "pending".into(),
            ..Default::default()
        },
        drop: false,
    };
    let active = Snapshot {
        plan: super::plan::Plan {
            pending: Some(pending.clone()),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(!super::can_switch_context(&active));

    let historical = Snapshot {
        manual_batch: true,
        closed: true,
        plan: super::plan::Plan {
            pending: Some(pending),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(super::can_switch_context(&historical));
}

#[test]
fn historical_pending_tasks_do_not_block_switching_to_current_batch() {
    let mut pending_task = task();
    pending(&mut pending_task, Phase::Selecting, true);

    let historical = Snapshot {
        manual_batch: true,
        closed: true,
        tasks: vec![pending_task],
        ..Default::default()
    };
    assert!(super::can_switch_context(&historical));
    assert!(historical.tasks[0].pending.is_some());

    let current = Snapshot {
        tasks: historical.tasks.clone(),
        ..Default::default()
    };
    assert!(!super::can_switch_context(&current));
}

#[test]
fn a_selected_sibling_stops_retries_but_preserves_swap_recovery() {
    let sibling = Course {
        id: "sibling".into(),
        code: "SAME".into(),
        ..Default::default()
    };
    let mut ordinary = task();
    ordinary.old_course = None;
    ordinary.course.code = "SAME".into();
    ordinary.phase = Phase::Selecting;
    assert!(super::blocked_by_selected_course(
        &ordinary,
        &[sibling.clone()]
    ));

    pending(&mut ordinary, Phase::Selecting, false);
    assert!(!super::blocked_by_selected_course(
        &ordinary,
        &[sibling.clone()]
    ));

    let mut swap = task();
    swap.course.code = "SAME".into();
    swap.phase = Phase::Restoring;
    assert!(!super::blocked_by_selected_course(&swap, &[sibling]));
}

#[test]
fn plan_rejection_only_clears_a_confirmed_submission() {
    let change = super::plan::Change {
        course: Course {
            id: "direct".into(),
            ..Default::default()
        },
        drop: false,
    };
    let mut plan = super::plan::Plan {
        pending: Some(change),
        ..Default::default()
    };
    assert!(plan.reject_pending().is_none());
    assert!(plan.pending.is_some());

    plan.pending_accepted = true;
    assert_eq!(plan.reject_pending().unwrap().course.id, "direct");
    assert!(plan.pending.is_none());
    assert!(!plan.pending_accepted);
}

#[test]
fn downgrade_only_at_exact_boundaries() {
    let mut t = task();
    for _ in 0..4 {
        t.failed();
    }
    assert_eq!(t.gear, Gear::Ultra);
    t.failed();
    assert_eq!((t.gear, t.failures), (Gear::High, 0));
    for _ in 0..29 {
        t.failed();
    }
    assert_eq!(t.gear, Gear::High);
    t.failed();
    assert_eq!((t.gear, t.failures), (Gear::Medium, 0));
    for _ in 0..100 {
        t.failed();
    }
    assert_eq!(t.gear, Gear::Medium);
    t.switch_gear(Gear::Ultra);
    assert_eq!(t.failures, 0);
}
#[test]
fn swap_waits_for_confirmed_drop_and_restores_on_full() {
    let mut t = task();
    pending(&mut t, Phase::Dropping, true);
    t.confirmed(true);
    assert!(t.pending.is_some());
    t.confirmed(false);
    assert_eq!(t.phase, Phase::Selecting);
    assert_eq!(t.gear, Gear::Ultra);
    pending(&mut t, Phase::Selecting, false);
    t.rejected(true, false, "已满".into());
    assert_eq!(t.phase, Phase::Restoring);
    assert_eq!(t.gear, Gear::Ultra);
    pending(&mut t, Phase::Restoring, false);
    t.confirmed(false);
    assert!(t.pending.is_some());
    t.confirmed(true);
    assert_eq!(t.phase, Phase::Monitoring);
    assert!(t.enabled);
}
#[test]
fn successful_new_course_finishes_swap() {
    let mut t = task();
    pending(&mut t, Phase::Selecting, false);
    t.confirmed(true);
    assert_eq!(t.phase, Phase::Completed);
    assert!(!t.enabled);
}
#[test]
fn durable_unresolved_write_survives_roundtrip() {
    let mut t = task();
    pending(&mut t, Phase::Dropping, true);
    let raw = serde_json::to_string(&t).unwrap();
    let restored: Task = serde_json::from_str(&raw).unwrap();
    assert_eq!(restored.pending.unwrap().phase, Phase::Dropping);
}
#[test]
fn errors_do_not_conflate_initialization_auth_and_network() {
    for (status, body, expected) in [
        (503, "初始化中", Failure::Network),
        (200, "系统初始化中", Failure::Initializing),
        (403, "Forbidden", Failure::Forbidden),
        (401, "", Failure::Session),
        (429, "", Failure::Throttled),
        (200, "{\"code\":\"-1\",\"msg\":\"人数已满\"}", Failure::Full),
        (404, "missing", Failure::Protocol),
    ] {
        assert_eq!(
            protocol::classify(status, "", body).unwrap_err().kind,
            expected
        );
    }
    assert_eq!(
        protocol::classify(302, "https://webvpn.szu.edu.cn/users/auth/cas", "")
            .unwrap_err()
            .kind,
        Failure::Needs2fa
    );
}
#[test]
fn hostname_boundary_is_strict() {
    for u in [
        "https://webvpn.szu.edu.cn/",
        "https://bkxk.webvpn.szu.edu.cn/",
    ] {
        assert!(session::vpn_url(&u.parse().unwrap()));
    }
    for u in [
        "https://webvpn.szu.edu.cn.evil.test/",
        "http://webvpn.szu.edu.cn/",
        "https://evilwebvpn.szu.edu.cn/",
        "https://user@webvpn.szu.edu.cn/",
    ] {
        assert!(!session::vpn_url(&u.parse().unwrap()));
    }
}
#[test]
fn callback_preserves_encoded_target() {
    let target = "https://bkxk.webvpn.szu.edu.cn/a?x=1&y=2";
    let url = session::auth_url(target).unwrap();
    let service = url
        .query_pairs()
        .find(|(k, _)| k == "service")
        .unwrap()
        .1
        .into_owned();
    let service: reqwest::Url = service.parse().unwrap();
    assert_eq!(
        service.query_pairs().find(|(k, _)| k == "url").unwrap().1,
        target
    );
}
#[test]
fn coordinates_require_four_distinct_in_bounds_points() {
    assert!(captcha::coordinates(&[[1, 20], [2, 30], [3, 40], [4, 50]]).is_ok());
    assert!(captcha::coordinates(&[[1, 20]; 4]).is_err());
    assert!(captcha::coordinates(&[[250, 20], [2, 30], [3, 40], [4, 50]]).is_err());
    assert!(captcha::coordinates(&[]).is_err());
}
#[test]
fn selection_uses_szu_form_and_lab_case() {
    let c = Context {
        student: "test".into(),
        batch: "batch".into(),
        campus: "01".into(),
        term: "term".into(),
    };
    let course = Course {
        id: "class".into(),
        category: "FANKC".into(),
        test_ids: vec!["lab1".into(), "lab2".into()],
        ..Default::default()
    };
    let add = protocol::selection(&c, &course, false);
    assert_eq!(add["data"]["testTeachingClassID"], "lab1,lab2");
    assert!(add["data"].get("chooseVolunteer").is_none());
    let ranked = protocol::selection(
        &c,
        &Course {
            rank: Some(3),
            ..course.clone()
        },
        false,
    );
    assert_eq!(ranked["data"]["chooseVolunteer"], "3");
    let drop = protocol::selection(&c, &course, true);
    assert_eq!(drop["data"]["operationType"], "2");
    assert!(drop["data"].get("testTeachingClassID").is_none());
    assert!(drop["data"].get("chooseVolunteer").is_none());
}
#[test]
fn sqlite_isolates_accounts_and_scopes() {
    let temp = tempfile::tempdir().unwrap();
    let db = Cache::open(&temp.path().join("cache.sqlite")).unwrap();
    db.put("a", "catalog", "batch1", &json!([1])).unwrap();
    db.put("b", "catalog", "batch1", &json!([2])).unwrap();
    assert_eq!(
        db.get::<serde_json::Value>("a", "catalog", "batch1")
            .unwrap(),
        Some(json!([1]))
    );
    assert!(db
        .get::<serde_json::Value>("a", "catalog", "batch2")
        .unwrap()
        .is_none());
}

#[test]
fn school_password_matches_reference_vectors() {
    assert_eq!(captcha::password("abc"), "N0QyMEFBM0M2ODQ0MTdGRg==");
    assert_eq!(captcha::password("test-password-123"),"QzVERjFGRUQ4OUI5NEZGRjc3QzUwODU3RUMwOUVCMzFDOTUwQjNGMjM0QjI5M0FFNjgxMUIzMDJGQUYwQUNFMDJCQTQzMzI3NUU0QUJERTQ=");
    assert_eq!(
        captcha::password("测试A😀"),
        "N0EyQzMzOUMwMzExOTk3OTA4MjJFMDRGMzM2ODQxMUI="
    );
}

#[test]
fn deployed_contract_parser_uses_named_functions() {
    let c = super::contract::parse(
        r#"function deleteVolunteerResult(e){return ajax(BaseUrl+"/sys/xsxkapp/elective/deleteVolunteer.do",e)} function queryProcess(){return ajax(BaseUrl+"/sys/xsxkapp/elective/process.do")} "#,
    );
    assert_eq!(c.drop_path.as_deref(), Some("elective/deleteVolunteer.do"));
    assert_eq!(c.process_path.as_deref(), Some("elective/process.do"));
}

#[test]
fn cookie_roundtrip_preserves_host_only_and_path() {
    let jar = session::jar("").unwrap();
    let url = "https://bkxk.webvpn.szu.edu.cn/xsxkapp/".parse().unwrap();
    jar.lock()
        .unwrap()
        .parse("test=value; Path=/xsxkapp/; HttpOnly; Secure", &url)
        .unwrap();
    let raw = session::serialize(&jar).unwrap();
    let loaded = session::jar(&raw).unwrap();
    let guard = loaded.lock().unwrap();
    let cookie = guard.iter_any().next().unwrap();
    assert!(
        matches!(&cookie.domain,cookie_store::CookieDomain::HostOnly(host) if host=="bkxk.webvpn.szu.edu.cn")
    );
    assert_eq!(
        guard
            .get_request_values(&"https://other.webvpn.szu.edu.cn/xsxkapp/".parse().unwrap())
            .count(),
        0
    );
    assert_eq!(
        guard
            .get_request_values(&"https://bkxk.webvpn.szu.edu.cn/elsewhere".parse().unwrap())
            .count(),
        0
    );
}
#[test]
fn single_attempt_stops_on_full() {
    let mut t = task();
    t.old_course = None;
    t.one_shot = true;
    pending(&mut t, Phase::Selecting, false);
    t.rejected(true, false, "已满".into());
    assert!(!t.enabled);
    assert!(t.pending.is_none());
}

#[test]
fn admission_rejection_keeps_authenticated_state_and_is_endpoint_specific() {
    let body = r#"{"data":null,"msg":"抱歉,未评教,学籍信息不对,无法选课!","code":"2","timestamp":"1791366161400"}"#;
    let error = protocol::classify_student(200, "", body).unwrap_err();
    assert_eq!(error.kind, Failure::AdmissionRestricted);
    let mut snapshot = Snapshot::default();
    snapshot.authenticated();
    snapshot.admission_failure(&error);
    assert!(snapshot.logged_in);
    assert_eq!(snapshot.authentication, Authentication::Authenticated);
    assert_eq!(snapshot.admission, Admission::Restricted);
    assert_eq!(
        snapshot.admission_message,
        "抱歉,未评教,学籍信息不对,无法选课!"
    );
    assert!(!snapshot.can_select());
    assert_eq!(
        protocol::classify(200, "", body).unwrap_err().kind,
        Failure::Business
    );
    assert_eq!(
        protocol::classify_student(401, "", body).unwrap_err().kind,
        Failure::Session
    );
}
#[test]
fn initialization_and_network_errors_do_not_revoke_a_verified_login() {
    let mut s = Snapshot::default();
    s.authenticated();
    s.admission_failure(&protocol::Error::new(Failure::Initializing, "系统初始化中"));
    assert!(s.logged_in);
    assert_eq!(s.admission, Admission::Initializing);
    s.admission_failure(&protocol::Error::new(Failure::Network, "超时"));
    assert!(s.logged_in);
    assert_eq!(s.admission, Admission::Unavailable);
    s.admission_failure(&protocol::Error::new(Failure::Session, "登录失效"));
    assert!(!s.logged_in);
    assert_eq!(s.authentication, Authentication::Expired);
}
#[test]
fn shared_cookie_delta_imports_browser_changes_without_overwriting_newer_native_values() {
    use super::school_cookies;
    let jar = session::jar("").unwrap();
    let url = "http://bkxk.szu.edu.cn/xsxkapp/".parse().unwrap();
    jar.lock()
        .unwrap()
        .parse("route=one; Path=/; HttpOnly", &url)
        .unwrap();
    let before = school_cookies::records(&jar, Mode::Campus);
    let browser = session::jar(&session::serialize(&jar).unwrap()).unwrap();
    browser
        .lock()
        .unwrap()
        .parse("route=two; Path=/; HttpOnly", &url)
        .unwrap();
    let changed = school_cookies::records(&browser, Mode::Campus);
    school_cookies::merge_browser_delta(&jar, Mode::Campus, &before, &changed, &before);
    assert_eq!(
        jar.lock()
            .unwrap()
            .get_request_values(&url)
            .next()
            .unwrap()
            .1,
        "two"
    );
    jar.lock()
        .unwrap()
        .parse("route=native-new; Path=/; HttpOnly", &url)
        .unwrap();
    school_cookies::merge_browser_delta(&jar, Mode::Campus, &before, &changed, &before);
    assert_eq!(
        jar.lock()
            .unwrap()
            .get_request_values(&url)
            .next()
            .unwrap()
            .1,
        "native-new"
    );
    assert!(!school_cookies::allowed(
        Mode::Campus,
        "evil.szu.edu.cn",
        "route"
    ));
    assert!(!school_cookies::allowed(
        Mode::Campus,
        "szu.edu.cn.evil.test",
        "JSESSIONID"
    ));
}
#[test]
fn cache_catalog_search_is_account_scoped_and_merges_existing_pages() {
    let dir = tempfile::tempdir().unwrap();
    let db = Cache::open(&dir.path().join("cache.sqlite")).unwrap();
    let context = Context {
        student: "a".into(),
        term: "term".into(),
        batch: "batch".into(),
        campus: "01".into(),
    };
    let query = Query {
        category: "TJKC".into(),
        keyword: String::new(),
        page: 0,
    };
    let courses = vec![Course {
        id: "one".into(),
        code: "C1".into(),
        name: "缓存课程".into(),
        ..Default::default()
    }];
    let scope = serde_json::to_string(&(context.clone(), query.clone())).unwrap();
    db.put("a", "catalog", &scope, &(&courses, false, 123_i64))
        .unwrap();
    let result = db.catalog("a", &context, &query).unwrap();
    assert_eq!(result["total"], 1);
    assert_eq!(result["coverage"], "partial");
    assert_eq!(result["complete"], false);
    assert_eq!(db.catalog("b", &context, &query).unwrap()["total"], 0);
    let mut other = courses.clone();
    db.mark_recommended(&context, &mut other).unwrap();
    assert!(other[0].recommended);
    other[0].teacher = "新教师".into();
    db.mark_recommended(&context, &mut other).unwrap();
    assert!(!other[0].recommended);
    db.put("a", "catalog", &scope, &(&other, true, 456_i64)).unwrap();
    db.mark_recommended(&context, &mut other).unwrap();
    assert!(other[0].recommended);
    let mut next = context.clone();
    next.batch = "next".into();
    db.mark_recommended(&next, &mut other).unwrap();
    assert!(!other[0].recommended);
}
#[test]
fn official_selection_satisfies_swap_without_an_additional_drop() {
    let mut t = task();
    t.phase = Phase::Monitoring;
    let selected = vec![t.course.clone(), t.old_course.clone().unwrap()];
    super::model::reconcile_membership(&mut t, &selected);
    assert_eq!(t.phase, Phase::Completed);
    assert!(t.pending.is_none());
    assert!(!t.enabled);
}
#[test]
fn write_ready_requires_current_account_session_and_task() {
    use super::{client::Client, session, Mode};
    let task = task();
    let s = Snapshot {
        running: true,
        context: Context {
            student: "stu".into(),
            batch: "batch".into(),
            ..Default::default()
        },
        tasks: vec![task.clone()],
        ..Default::default()
    };
    let mut client = Client::from_jar(
        Mode::Campus,
        "token".into(),
        session::jar("").unwrap(),
        "stu".into(),
    )
    .unwrap();
    client.generation = 7;
    let assert_ready = |s: &Snapshot, client: &Client, shared_gen: u64, expected: Option<usize>| {
        assert_eq!(
            super::write_ready(
                s,
                "stu",
                client.mode,
                shared_gen,
                client.generation,
                &task.id,
            ),
            expected
        );
    };
    assert_ready(&s, &client, 7, Some(0));
    assert_ready(&s, &client, 8, None);
    let mut stale = s.clone();
    stale.context.batch.clear();
    assert_ready(&stale, &client, 7, None);
    let mut switched = s.clone();
    switched.context.student = "other".into();
    assert_ready(&switched, &client, 7, None);
    let mut stopped = s.clone();
    stopped.running = false;
    assert_ready(&stopped, &client, 7, None);
    let mut resolved = s.clone();
    resolved.tasks[0].phase = Phase::Completed;
    assert_ready(&resolved, &client, 7, None);
    let mut missing = s.clone();
    missing.tasks[0].id = "another".into();
    assert_ready(&missing, &client, 7, None);
    let mut with_pending = s.clone();
    pending(&mut with_pending.tasks[0], Phase::Selecting, false);
    assert_ready(&with_pending, &client, 7, None);
    let mut mode_changed = s.clone();
    mode_changed.mode = Mode::Webvpn;
    assert_ready(&mode_changed, &client, 7, None);
    assert!(super::task_by_id(&s, "missing").is_none());
    assert_eq!(
        super::task_by_id(&s, &task.id).map(|t| t.id.as_str()),
        Some(task.id.as_str())
    );
}
#[test]
fn pending_timeout_preserves_pending_and_stops_retry() {
    let mut t = task();
    pending(&mut t, Phase::Selecting, false);
    let sent_at = t.pending.as_ref().unwrap().sent_at;
    assert!(!super::pending_expired(
        t.pending.as_ref().unwrap(),
        sent_at + 59_999
    ));
    assert!(super::pending_expired(
        t.pending.as_ref().unwrap(),
        sent_at + 60_000
    ));
    assert_eq!(super::PENDING_TIMEOUT_MS, 60_000);
    let mut zero = task();
    zero.pending = Some(PendingWrite {
        class_id: "new".into(),
        dropping: false,
        phase: Phase::Selecting,
        sent_at: 0,
        accepted: false,
    });
    assert!(!super::pending_expired(
        zero.pending.as_ref().unwrap(),
        sent_at + 60_000
    ));
}

#[test]
fn exam_report_tracks_requested_term_and_current_exams_separately() {
    use super::model::{ExamReport, ExamTerm};
    fn report(term: &str) -> ExamReport {
        ExamReport {
            term_id: term.into(),
            term_name: term.into(),
            terms: vec![ExamTerm {
                id: term.into(),
                name: term.into(),
            }],
            ..Default::default()
        }
    }
    let mut s = Snapshot {
        context: Context {
            term: "2025-2026-2".into(),
            ..Default::default()
        },
        exams: Some(report("2025-2026-2")),
        ..Default::default()
    };
    let requested = "2026-2027-1";
    let current = report(requested);
    let is_current = s.context.term.is_empty() || s.context.term == requested;
    assert!(!is_current);
    {
        let state = &mut s;
        if is_current {
            state.exams = Some(current.clone());
        } else if state.exams.as_ref().is_none_or(|c| c.term_id == requested)
            && state.exams.as_ref() != Some(&current)
        {
            state.exams = Some(current.clone());
        }
    }
    assert_eq!(s.exams.as_ref().unwrap().term_id, "2025-2026-2");
    let stored_current = Some(current);
    assert_eq!(stored_current.as_ref().unwrap().term_id, requested);
}
#[test]
fn academic_recalculation_stale_marker_allows_retry() {
    assert!(!super::academic_recalculation_stale(1000, 1000 + 179_999));
    assert!(super::academic_recalculation_stale(1000, 1000 + 180_000));
}
#[test]
fn official_changes_pause_only_the_affected_swap_and_pending_results_stay_pending() {
    let mut t = task();
    t.phase = Phase::Monitoring;
    super::model::reconcile_membership(&mut t, &[]);
    assert!(!t.enabled);
    let mut t = task();
    pending(&mut t, Phase::Restoring, false);
    let new = t.course.clone();
    super::model::reconcile_membership(&mut t, &[new.clone()]);
    assert!(t.pending.is_some());
    assert!(t.goal_observed);
    let old = t.old_course.clone().unwrap();
    super::model::reconcile_membership(&mut t, &[new, old]);
    assert_eq!(t.phase, Phase::Completed);
    assert!(!t.enabled);
}

#[test]
fn restart_retry_delay_backs_off_and_caps() {
    assert_eq!(super::restart_retry_delay_ms(0), 10_000);
    assert_eq!(super::restart_retry_delay_ms(1), 20_000);
    assert_eq!(super::restart_retry_delay_ms(2), 30_000);
    assert_eq!(super::restart_retry_delay_ms(9), 30_000);
}
