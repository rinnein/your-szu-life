use std::collections::HashSet;

use chrono::{NaiveDateTime, TimeZone};
use tauri::Manager;

use super::model::{TodoItem, TodoKind};
use szu_core::campus_payments::ElectricityStatusView;
use szu_enrollment::enrollment::evaluation::{self as teaching_evaluation, PendingSummary};
use szu_enrollment::enrollment::model::ExamReport;
use szu_lms::lms::model::Snapshot as LmsSnapshot;
use szu_oj::oj::OjDeadline;
use szu_uooc::uooc::model::{SessionStatus, Snapshot as UoocSnapshot};
use szu_uooc::uooc::Assessments;

const DAY_MS: i64 = 86_400_000;

/// 一次聚合的结果。
///
/// `trusted` 表示本次聚合中「当前视图完整」的来源：只有这些来源名下缺失的待办
/// 才能被当作「确认关闭」并清理提醒记录。网络失败、5xx、登录失效都会让对应来源
/// 不进入该集合，避免把暂时不可用的待办误判为已关闭。
#[derive(Clone, Debug, Default)]
pub struct Aggregate {
    pub items: Vec<TodoItem>,
    pub trusted: HashSet<TodoKind>,
}

/// 聚合全部来源。任一来源未初始化或暂不可用时跳过，不影响其它来源。
pub fn aggregate(app: &tauri::AppHandle) -> Aggregate {
    let now = chrono::Utc::now().timestamp_millis();
    let mut items = Vec::new();
    let mut trusted = HashSet::new();

    if let Ok(service) = szu_oj::oj::service(app) {
        let view = service.deadlines_view();
        // OJ 缓存只在扫描成功时整体替换；缓存完整时，列表里缺失即代表
        // 截止、全部通过或被服务端移除。
        if view.complete {
            trusted.insert(TodoKind::OjQuiz);
        }
        items.extend(from_oj(view.rows, now));
    }
    if let Ok(service) = szu_uooc::uooc::service(app) {
        let snapshot = service.snapshot();
        let assessments = service.assessments();
        trusted.extend(uooc_trusted_kinds(&snapshot, &assessments));
        items.extend(from_uooc(&snapshot, &assessments, now));
    }
    if let Ok(service) = szu_lms::lms::service(app) {
        let snapshot = service.snapshot();
        if lms_trusted(&snapshot) {
            trusted.insert(TodoKind::LmsHomework);
        }
        items.extend(from_lms(&snapshot, now));
    }
    if let Some(store) = app.try_state::<szu_core::campus_payments::CampusPaymentsStore>() {
        let status = szu_core::campus_payments::electricity::status(&store.electricity);
        if electricity_trusted(&status) {
            trusted.insert(TodoKind::ElectricityOutage);
        }
        items.extend(from_electricity(&status, now));
    }
    if let Some(store) = app.try_state::<szu_enrollment::enrollment::Store>() {
        if let Some(report) = store.0.exams() {
            if store.0.exams_trusted() {
                trusted.insert(TodoKind::ExamSchedule);
            }
            items.extend(from_exams(&report, now));
        }
    }
    if app
        .try_state::<teaching_evaluation::EvaluationStore>()
        .is_some()
    {
        // 评教摘要由 jxpj 模块的 30 分钟缓存派生；失败时 trusted 为 false，
        // 保留已有待办但不清理提醒记录。
        let summary = teaching_evaluation::summary(app);
        if summary.trusted {
            trusted.insert(TodoKind::EvaluationPending);
        }
        items.extend(from_evaluation(summary, now));
    }

    items.sort_by_key(|item| item.due_at_ms);
    Aggregate { items, trusted }
}

/// UOOC 的课程列表与 `Ready` 在同一次成功请求里更新；考试/作业列表还要等待
/// `refresh_assessments` 全量成功。否则重启后内存中的空列表会被误当成
/// 「全部考试/作业都已完成」。
pub fn uooc_trusted_kinds(
    snapshot: &UoocSnapshot,
    assessments: &Assessments,
) -> Vec<TodoKind> {
    if snapshot.session != SessionStatus::Ready {
        return Vec::new();
    }
    let mut kinds = vec![TodoKind::UoocCourseEnd, TodoKind::UoocCaptchaRequired];
    if assessments.loaded {
        kinds.push(TodoKind::UoocExam);
        kinds.push(TodoKind::UoocHomework);
    }
    kinds
}

/// 畅课刷新失败只会把 session 设为 `Unavailable` 并保留旧缓存，
/// 此时不能把缺失项当作已关闭。
pub fn lms_trusted(snapshot: &LmsSnapshot) -> bool {
    snapshot.session == szu_lms::lms::model::SessionState::Ready && snapshot.fetched_at.is_some()
}

/// 只有有效、且与当前宿舍设置匹配的缓存才能确认「没有断电预测」。
pub fn electricity_trusted(status: &ElectricityStatusView) -> bool {
    !status.expired && status.remaining.is_some()
}

/// 标题含此标记的测验不计入成绩，因此不进入首页待办，也不触发截止提醒。
const UNGRADED_MARKER: &str = "不计分";

pub fn from_oj(deadlines: Vec<OjDeadline>, now: i64) -> Vec<TodoItem> {
    deadlines
        .into_iter()
        .filter(|contest| contest.end > now)
        .filter(|contest| !contest.title.contains(UNGRADED_MARKER))
        .filter(|contest| {
            !(contest.has_progress && contest.total > 0 && contest.accepted >= contest.total)
        })
        .map(|contest| TodoItem {
            id: format!("oj:{}:{}", contest.site_id, contest.id),
            kind: TodoKind::OjQuiz,
            title: contest.title,
            subtitle: Some(format!(
                "{} · {}",
                contest.site_name,
                if contest.is_exam { "考试" } else { "测验" }
            )),
            start_at_ms: (contest.begin > 0 && contest.begin < contest.end)
                .then_some(contest.begin),
            due_at_ms: contest.end,
            route: format!(
                "/study/oj?site={}&contest={}",
                encode_query(&contest.site_id),
                encode_query(&contest.id)
            ),
            external_url: None,
            urgent: contest.end - now < DAY_MS,
        })
        .collect()
}

pub fn from_uooc(
    snapshot: &UoocSnapshot,
    assessments: &Assessments,
    now: i64,
) -> Vec<TodoItem> {
    if snapshot.session != SessionStatus::Ready {
        return Vec::new();
    }

    let mut items = Vec::new();

    // 验证码/AFS 会阻断自动提交：这里只发一条汇总待办，避免多门课程各占一行
    // 把首页待办列表刷满。答案是否成功暂存到官网取决于每门课的提交结果，文案
    // 不做断言，精确的暂存状态由各测验的 message 展示。没有匹配项时自然消失，
    // 该 kind 在 trusted 集合里，可由聚合确认清理提醒记录。
    let captcha_count = snapshot
        .quizzes
        .values()
        .filter(|quiz| {
            snapshot
                .user
                .as_ref()
                .is_some_and(|user| quiz.account_id == user.id)
                && szu_uooc::uooc::quiz::captcha_required(quiz)
        })
        .count();
    if captcha_count > 0 {
        items.push(TodoItem {
            id: "uooc:captcha:aggregate".into(),
            kind: TodoKind::UoocCaptchaRequired,
            title: "UOOC 测验需要手动完成验证码".into(),
            subtitle: Some(format!(
                "{captcha_count} 门课程的测验请在官网完成验证码并提交"
            )),
            start_at_ms: None,
            due_at_ms: end_of_local_day(now),
            route: "/study/uooc".into(),
            external_url: None,
            urgent: true,
        });
    }

    for course in &snapshot.courses {
        let Some(due_at) = parse_uooc_datetime(&course.end_date) else {
            continue;
        };
        if due_at <= now {
            continue;
        }
        items.push(TodoItem {
            id: format!("uooc:course:{}", course.id),
            kind: TodoKind::UoocCourseEnd,
            title: format!("{} 课程结课", course.title),
            subtitle: Some("UOOC · 课程结课".into()),
            start_at_ms: None,
            due_at_ms: due_at,
            route: "/study/uooc?tab=courses".into(),
            external_url: None,
            urgent: due_at - now < 3 * DAY_MS,
        });
    }

    for exam in &assessments.exams {
        if exam_completed(exam) {
            continue;
        }
        let Some(due_at) = parse_uooc_datetime(&exam.end_time) else {
            continue;
        };
        if due_at <= now {
            continue;
        }
        items.push(TodoItem {
            id: format!("uooc:exam:{}", exam.id),
            kind: TodoKind::UoocExam,
            title: exam.title.clone(),
            subtitle: Some(format!("{} · 考试", exam.course_name)),
            start_at_ms: parse_uooc_datetime(&exam.start_time).filter(|start| *start < due_at),
            due_at_ms: due_at,
            route: "/study/uooc?tab=exams&subtab=exam".into(),
            external_url: None,
            urgent: due_at - now < DAY_MS,
        });
    }

    for homework in &assessments.homeworks {
        if homework_completed(homework) {
            continue;
        }
        let Some(due_at) = parse_uooc_datetime(&homework.end_time) else {
            continue;
        };
        if due_at <= now {
            continue;
        }
        items.push(TodoItem {
            id: format!("uooc:homework:{}", homework.id),
            kind: TodoKind::UoocHomework,
            title: homework.title.clone(),
            subtitle: Some(format!("{} · 作业", homework.course_name)),
            start_at_ms: parse_uooc_datetime(&homework.start_time).filter(|start| *start < due_at),
            due_at_ms: due_at,
            route: "/study/uooc?tab=exams&subtab=homework".into(),
            external_url: None,
            urgent: due_at - now < DAY_MS,
        });
    }

    items
}

fn exam_completed(exam: &szu_uooc::uooc::model::ExamTask) -> bool {
    exam.can_view
        || exam.status_code >= 20
        || exam.status_text == "已批改"
        || exam.score.is_some()
        || (exam.chance > 0 && exam.submit_count >= exam.chance)
}

fn homework_completed(homework: &szu_uooc::uooc::model::HomeworkTask) -> bool {
    homework.can_view
        || homework.status_code >= 20
        || homework.status_text == "已批改"
        || homework.score.is_some()
        || (homework.chance > 0 && homework.submit_count >= homework.chance)
}

pub fn from_lms(snapshot: &LmsSnapshot, now: i64) -> Vec<TodoItem> {
    if snapshot.session != szu_lms::lms::model::SessionState::Ready {
        return Vec::new();
    }

    snapshot
        .todos
        .iter()
        .filter_map(|todo| {
            let due_at = parse_rfc3339_millis(&todo.end_time)?;
            if due_at <= now {
                return None;
            }
            Some(TodoItem {
                id: format!("lms:homework:{}", todo.id),
                kind: TodoKind::LmsHomework,
                title: todo.title.clone(),
                subtitle: Some(format!("畅课 · {}", todo.course_name)),
                // 畅课待办接口只给截止时间，没有任务开始时间。
                start_at_ms: None,
                due_at_ms: due_at,
                route: "/study/lms".into(),
                external_url: Some(format!(
                    "https://lms.szu.edu.cn/course/{}/learning-activity#/{}?view=scores",
                    todo.course_id, todo.id
                )),
                urgent: due_at - now < DAY_MS,
            })
        })
        .collect()
}

/// 电费预警统一并入待办。
///
/// 低电量（`low`）即使算不出估算耗尽日也要生成一条「当天 23:59 前充值」的待办，
/// 避免原来每日后台推送被移除后漏报；算得出时取估算耗尽的那一天。
///
/// 读数过期（门户连续几天没发布）**不再**让预警消失：有效余额已经按实际经过的
/// 天数扣过，透支/低电量正是这段延迟期最需要提醒的事。过期只在副标题里注明。
pub fn from_electricity(status: &ElectricityStatusView, now: i64) -> Vec<TodoItem> {
    // `estimated_days_left` 已经把读数换成「此刻还剩多少」，因此预计耗尽日从
    // 现在起算；再落到那一天的日终，估算的小时抖动就不会改写去重键。
    let estimate = status
        .estimated_days_left
        .filter(|days| *days >= 0.0)
        .map(|days| end_of_local_day(now + (days * DAY_MS as f64) as i64));
    let due_at = if status.low {
        estimate.unwrap_or_else(|| end_of_local_day(now))
    } else {
        match estimate {
            Some(due) => due,
            None => return Vec::new(),
        }
    };

    let remaining_text = status
        .remaining
        .map(|remaining| {
            // 学校允许透支，电表结算延迟时会出现负数余额。
            if remaining < 0.0 {
                format!("（已透支 {:.1} 度）", -remaining)
            } else {
                format!("（剩余约 {remaining:.1} 度）")
            }
        })
        .unwrap_or_default();
    let stale_note = if status.expired {
        " · 读数已过期"
    } else {
        ""
    };
    let (title, subtitle, urgent) = if status.low {
        // `warning_reason` 区分「透支」「低于 5 度」与「预计可用不足 1 天」，
        // 直接作为标题更准确。
        (
            status
                .warning_reason
                .clone()
                .unwrap_or_else(|| "宿舍电量不足，请及时充值。".into()),
            format!("宿舍电费监控 · 电费预警{remaining_text}{stale_note}"),
            true,
        )
    } else {
        (
            format!("预计电量耗尽{remaining_text}"),
            format!("宿舍电费监控 · 预估断电日期{stale_note}"),
            due_at - now < DAY_MS,
        )
    };

    vec![TodoItem {
        id: "electricity:outage-forecast".into(),
        kind: TodoKind::ElectricityOutage,
        title,
        subtitle: Some(subtitle),
        start_at_ms: None,
        due_at_ms: due_at,
        route: "/life/campus-payments/recharge".into(),
        external_url: None,
        urgent,
    }]
}

/// 教务考试安排：按考试结束时间作为截止，开始时间触发「任务开始」提醒。
pub fn from_exams(report: &ExamReport, now: i64) -> Vec<TodoItem> {
    report
        .items
        .iter()
        .filter_map(|exam| {
            let start = exam.start_at?;
            let end = exam.end_at.unwrap_or(start);
            if end <= now {
                return None;
            }
            let title = match (exam.course_name.is_empty(), exam.exam_name.is_empty()) {
                (false, false) => format!("{} · {}", exam.course_name, exam.exam_name),
                (false, true) => format!("{} 考试", exam.course_name),
                (true, false) => exam.exam_name.clone(),
                (true, true) => return None,
            };
            let location = if exam.location.is_empty() {
                exam.room_code.clone()
            } else {
                exam.location.clone()
            };
            let mut parts = vec!["教务考试".to_string()];
            if !location.is_empty() {
                parts.push(location);
            }
            if !exam.seat_no.is_empty() {
                parts.push(format!("座位 {}", exam.seat_no));
            }
            Some(TodoItem {
                id: format!("exam:{}", exam.id),
                kind: TodoKind::ExamSchedule,
                title,
                subtitle: Some(parts.join(" · ")),
                start_at_ms: (start < end).then_some(start),
                due_at_ms: end,
                route: "/study/exams".into(),
                external_url: None,
                urgent: end - now < DAY_MS,
            })
        })
        .collect()
}

/// 评教未完成：始终是一条「当天截止」的提醒，点进评教页一键完成。
///
/// `due_at_ms` 跟随当天 23:59:59.999 变化而 `kind|id` 保持稳定，因此初次探测只
/// 触发一次，提前量提醒每天重新上膛；全部评完后由可信来源确认关闭。
pub fn from_evaluation(summary: PendingSummary, now: i64) -> Vec<TodoItem> {
    if summary.pending_records == 0 {
        return Vec::new();
    }
    vec![TodoItem {
        id: "evaluation:pending".into(),
        kind: TodoKind::EvaluationPending,
        title: "评教未完成".into(),
        subtitle: Some(format!(
            "点击一键完成 · {} 位教师待评",
            summary.pending_records
        )),
        start_at_ms: None,
        due_at_ms: end_of_local_day(now),
        route: "/study/evaluation".into(),
        external_url: None,
        urgent: true,
    }]
}

/// UOOC 的时间是本地时间字符串：`2026-10-30 18:00:00`、`2026/10/14` 等。
/// 仅日期的值按当天 23:59:59 处理，与前端 `new Date(...)` 的语义保持一致。
pub fn parse_uooc_datetime(raw: &str) -> Option<i64> {
    let normalized = raw.replace('/', "-");
    let trimmed = normalized.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(trimmed) {
        return Some(parsed.timestamp_millis());
    }

    let with_time = if trimmed.contains(' ') {
        trimmed.to_string()
    } else {
        format!("{trimmed} 23:59:59")
    };
    for format in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(&with_time, format) {
            return chrono::Local
                .from_local_datetime(&naive)
                .single()
                .map(|value| value.timestamp_millis());
        }
    }
    None
}

fn parse_rfc3339_millis(raw: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|value| value.timestamp_millis())
}

/// 指定时刻所在本地日期的结束时刻（23:59:59.999）。
fn end_of_local_day(ms: i64) -> i64 {
    let today = chrono::Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|value| value.date_naive());
    today
        .and_then(|date| date.succ_opt())
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .and_then(|naive| chrono::Local.from_local_datetime(&naive).single())
        .map(|value| value.timestamp_millis() - 1)
        .unwrap_or(ms + DAY_MS)
}

/// 与前端 `encodeURIComponent` 等价的最小实现，用于 OJ 的路由参数。
fn encode_query(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(byte as char);
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}
