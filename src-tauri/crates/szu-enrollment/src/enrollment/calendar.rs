use super::{
    model::{ExamItem, ExamReport},
    protocol::{Error, Failure, Result},
};
use chrono::{TimeZone, Utc};
use std::path::{Path, PathBuf};
use tauri::Manager;

/// 生成考试日程 `.ics` 并交给系统日历打开。
pub(super) fn export_and_open(
    app: &tauri::AppHandle,
    report: &ExamReport,
    ids: Option<&[String]>,
) -> Result<(usize, PathBuf)> {
    let (ics, count) = build_ics(report, ids, chrono::Utc::now().timestamp_millis());
    if count == 0 {
        return Err(Error::new(Failure::Business, "没有可添加到日历的考试安排"));
    }
    let dir = app
        .path()
        .app_cache_dir()
        .map_err(|_| Error::new(Failure::Protocol, "无法确定日历文件目录"))?
        .join("calendar");
    std::fs::create_dir_all(&dir)
        .map_err(|_| Error::new(Failure::Protocol, "无法创建日历文件目录"))?;
    let file_name = format!("exam-schedule-{}.ics", safe_file_part(&report.term_id));
    let path = dir.join(file_name);
    std::fs::write(&path, ics).map_err(|_| Error::new(Failure::Protocol, "写入日历文件失败"))?;
    open_ics(app, &path).map_err(|message| Error::new(Failure::Network, message))?;
    Ok((count, path))
}

fn safe_file_part(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
        .collect();
    if cleaned.is_empty() {
        "exams".into()
    } else {
        cleaned
    }
}

pub(super) fn build_ics(report: &ExamReport, ids: Option<&[String]>, now: i64) -> (String, usize) {
    let selected: Vec<&ExamItem> = report
        .items
        .iter()
        .filter(|item| item.start_at.is_some() && item.end_at.is_some())
        .filter(|item| match ids {
            Some(ids) => ids.iter().any(|id| id == &item.id),
            None => item.end_at.is_some_and(|end| end > now),
        })
        .collect();
    let stamp = Utc::now().format("%Y%m%dT%H%M%SZ");
    let mut lines = vec![
        "BEGIN:VCALENDAR".to_string(),
        "VERSION:2.0".to_string(),
        "PRODID:-//your-szu-life//Exam Schedule//ZH".to_string(),
        "CALSCALE:GREGORIAN".to_string(),
        "METHOD:PUBLISH".to_string(),
        fold_line(&format!(
            "X-WR-CALNAME:{}",
            escape_text(&format!("考试安排 - {}", report.term_name))
        )),
    ];
    for item in &selected {
        let start = item.start_at.unwrap_or(now);
        let end = item.end_at.unwrap_or(start);
        let summary = if item.course_name.is_empty() {
            item.exam_name.clone()
        } else if item.exam_name.is_empty() {
            format!("{} 考试", item.course_name)
        } else {
            format!("{} {}", item.course_name, item.exam_name)
        };
        let location = if item.location.is_empty() {
            item.room_code.clone()
        } else if item.room_code.is_empty() || item.location.contains(&item.room_code) {
            item.location.clone()
        } else {
            format!("{}（{}）", item.location, item.room_code)
        };
        let mut details = Vec::new();
        if !item.course_name.is_empty() {
            let code = match (item.course_code.is_empty(), item.room_code.is_empty()) {
                (false, _) => format!("（{}）", item.course_code),
                _ => String::new(),
            };
            details.push(format!("课程：{}{}", item.course_name, code));
        }
        if !item.exam_name.is_empty() {
            details.push(format!("考试：{}", item.exam_name));
        }
        if !item.display_time.is_empty() {
            details.push(format!("时间：{}", item.display_time));
        } else if !item.date.is_empty() {
            details.push(format!(
                "时间：{} {}-{}",
                item.date, item.start_time, item.end_time
            ));
        }
        if !location.is_empty() {
            details.push(format!("地点：{}", location));
        }
        if !item.seat_no.is_empty() {
            details.push(format!("座位号：{}", item.seat_no));
        }
        if !item.exam_no.is_empty() {
            details.push(format!("考场号：{}", item.exam_no));
        }
        if !item.teacher.is_empty() {
            details.push(format!("主监考：{}", item.teacher));
        }
        if let Some(credits) = item.credits {
            details.push(format!("学分：{}", format_number(credits)));
        }
        if !item.arrange_mode.is_empty() {
            details.push(format!("排考方式：{}", item.arrange_mode));
        }
        let uid = format!(
            "exam-{}-{}@your-szu-life",
            safe_uid(&item.term_id),
            safe_uid(&item.id)
        );
        lines.push("BEGIN:VEVENT".to_string());
        lines.push(fold_line(&format!("UID:{}", uid)));
        lines.push(format!("DTSTAMP:{}", stamp));
        lines.push(fold_line(&format!("DTSTART:{}", utc_label(start))));
        lines.push(fold_line(&format!("DTEND:{}", utc_label(end))));
        lines.push(fold_line(&format!("SUMMARY:{}", escape_text(&summary))));
        if !location.is_empty() {
            lines.push(fold_line(&format!("LOCATION:{}", escape_text(&location))));
        }
        if !details.is_empty() {
            lines.push(fold_line(&format!(
                "DESCRIPTION:{}",
                escape_text(&details.join("\n"))
            )));
        }
        lines.push("STATUS:CONFIRMED".to_string());
        lines.push("TRANSP:OPAQUE".to_string());
        lines.push("END:VEVENT".to_string());
    }
    lines.push("END:VCALENDAR".to_string());
    let mut ics = lines.join("\r\n");
    ics.push_str("\r\n");
    (ics, selected.len())
}

fn utc_label(ms: i64) -> String {
    Utc.timestamp_millis_opt(ms)
        .single()
        .map(|value| value.format("%Y%m%dT%H%M%SZ").to_string())
        .unwrap_or_else(|| "19700101T000000Z".into())
}

fn safe_uid(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
                ch
            } else {
                '-'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "exam".into()
    } else {
        cleaned
    }
}

fn format_number(value: f64) -> String {
    if (value.fract()).abs() < f64::EPSILON {
        format!("{value:.0}")
    } else {
        format!("{value:.1}")
    }
}

fn escape_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            other => out.push(other),
        }
    }
    out
}

/// RFC 5545 折行：每行不超过 75 个 UTF-8 字节，续行以空格开头。
fn fold_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len() + 8);
    let mut bytes = 0usize;
    for ch in line.chars() {
        let len = ch.len_utf8();
        if bytes + len > 75 {
            out.push_str("\r\n ");
            bytes = 1;
        }
        out.push(ch);
        bytes += len;
    }
    out
}

#[cfg(target_os = "android")]
fn open_ics(app: &tauri::AppHandle, path: &Path) -> std::result::Result<(), String> {
    let _ = app;
    let context = ndk_context::android_context();
    let vm =
        unsafe { jni::JavaVM::from_raw(context.vm().cast()) }.map_err(|error| error.to_string())?;
    let mut environment = vm
        .attach_current_thread()
        .map_err(|error| error.to_string())?;
    let context_object = std::mem::ManuallyDrop::new(unsafe {
        jni::objects::JObject::from_raw(context.context().cast())
    });
    let path_string = environment
        .new_string(path.to_string_lossy().into_owned())
        .map_err(|error| error.to_string())?;
    let class_loader = environment
        .call_method(
            &*context_object,
            "getClassLoader",
            "()Ljava/lang/ClassLoader;",
            &[],
        )
        .map_err(|error| error.to_string())?
        .l()
        .map_err(|error| error.to_string())?;
    let class_name = environment
        .new_string("in.rinne.your_szu_life.CalendarBridge")
        .map_err(|error| error.to_string())?;
    let class = environment
        .call_method(
            &class_loader,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[jni::objects::JValue::Object(&class_name)],
        )
        .map_err(|error| error.to_string())?
        .l()
        .map_err(|error| error.to_string())?;
    let result = environment
        .call_static_method(
            jni::objects::JClass::from(class),
            "openIcs",
            "(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;",
            &[
                jni::objects::JValue::Object(&*context_object),
                jni::objects::JValue::Object(&path_string),
            ],
        )
        .map_err(|error| error.to_string())?
        .l()
        .map_err(|error| error.to_string())?;
    let message: String = environment
        .get_string(&jni::objects::JString::from(result))
        .map_err(|error| error.to_string())?
        .into();
    if message.is_empty() {
        Ok(())
    } else {
        Err(message)
    }
}

#[cfg(not(target_os = "android"))]
fn open_ics(app: &tauri::AppHandle, path: &Path) -> std::result::Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_path(path.to_string_lossy().into_owned(), None::<&str>)
        .map_err(|error| {
            if error.to_string().is_empty() {
                "没有可用于打开日历文件的应用".to_string()
            } else {
                format!("无法打开系统日历：{error}")
            }
        })
}

#[cfg(test)]
mod tests {
    use super::{build_ics, escape_text, fold_line};
    use crate::enrollment::model::{ExamItem, ExamReport};

    fn exam(id: &str, start: i64, end: i64) -> ExamItem {
        ExamItem {
            id: id.into(),
            term_id: "2026-2027-1".into(),
            course_code: "CS101".into(),
            course_name: "数据结构".into(),
            exam_name: "期末考试".into(),
            date: "2027-01-04".into(),
            start_time: "14:00".into(),
            end_time: "15:30".into(),
            display_time: "2027年01月04日(星期一)14:00-15:30".into(),
            start_at: Some(start),
            end_at: Some(end),
            location: "致理楼L1-603".into(),
            room_code: "03106030".into(),
            seat_no: "38".into(),
            exam_no: "10".into(),
            teacher: "张老师".into(),
            college: "计算机与软件学院".into(),
            credits: Some(4.0),
            arrange_mode: "统一安排时间地点".into(),
        }
    }

    fn report(items: Vec<ExamItem>) -> ExamReport {
        ExamReport {
            term_id: "2026-2027-1".into(),
            term_name: "2026-2027学年第一学期".into(),
            terms: Vec::new(),
            items,
            unscheduled: Vec::new(),
            updated_at: 0,
        }
    }

    #[test]
    fn exports_future_exams_with_full_details() {
        let now = 1_799_000_000_000;
        let report = report(vec![
            exam("future", now + 86_400_000, now + 86_400_000 + 5_400_000),
            exam("past", now - 86_400_000, now - 86_000_000),
        ]);
        let (ics, count) = build_ics(&report, None, now);
        assert_eq!(count, 1);
        assert!(ics.starts_with("BEGIN:VCALENDAR\r\n"));
        assert!(ics.contains("BEGIN:VEVENT\r\n"));
        assert!(ics.contains("SUMMARY:数据结构 期末考试\r\n"));
        assert!(ics.contains("LOCATION:致理楼L1-603（03106030）\r\n"));
        assert!(ics.contains("DTSTART:"));
        assert!(ics.contains("DTEND:"));
        assert!(ics.contains("座位号：38"));
        assert!(ics.contains("考场号：10"));
        assert!(ics.contains("课程：数据结构（CS101）"));
        assert!(!ics.contains("UID:exam-2026-2027-1-past"));
        assert!(ics.ends_with("END:VCALENDAR\r\n"));
    }

    #[test]
    fn explicit_ids_include_past_exams() {
        let now = 1_799_000_000_000;
        let report = report(vec![
            exam("future", now + 86_400_000, now + 86_400_000 + 5_400_000),
            exam("past", now - 86_400_000, now - 86_000_000),
        ]);
        let (ics, count) = build_ics(&report, Some(&["past".to_string()]), now);
        assert_eq!(count, 1);
        assert!(ics.contains("UID:exam-2026-2027-1-past@your-szu-life"));
    }

    #[test]
    fn escaped_text_and_long_lines_follow_ics_rules() {
        assert_eq!(escape_text("a;b,c\\d\ne"), "a\\;b\\,c\\\\d\\ne");
        let line = format!("DESCRIPTION:{}", "考试".repeat(20));
        let folded = fold_line(&line);
        assert!(folded.contains("\r\n "));
        for part in folded.split("\r\n") {
            assert!(part.len() <= 75);
        }
        assert_eq!(folded.replace("\r\n ", ""), line);
    }
}
