//! 把用户自己作答的题单打包成 uooc-qa-share 隔离区（/api/share/bundles）可接受的 JSON。
//! 仅含题干、选项与用户本人作答，不含官网标准答案、分数或批改结果。

use super::quiz::{model::{Answers, Kind, Question, }, qa, richtext};
use super::quiz::qa::QaUploadOption;
use serde_json::{json, Value};

/// 从试卷题目与用户作答生成分享题单 JSON。
pub fn build_own_answer_bundle(
    cid: &str,
    tid: &str,
    task_name: &str,
    course_name: &str,
    questions: &[Question],
    answers: &Answers,
) -> Result<String, String> {
    let mut ctx = richtext::UploadContext::new();
    let mut items = Vec::with_capacity(questions.len());
    for q in questions {
        let own = answers.get(&q.id).map(|v| v.as_slice()).unwrap_or(&[]);
        if own.is_empty() {
            continue;
        }
        let q_type = match q.kind {
            Kind::Single => "single",
            Kind::Multiple => "multiple",
            Kind::Text => "text",
            Kind::Subjective => "text",
        };
        let stem = richtext::prepare_rich_text_for_upload(&q.text, &[], &mut ctx);
        let options: Vec<QaUploadOption> = q
            .options
            .iter()
            .map(|o| QaUploadOption {
                id: richtext::clean_rich_text(&o.id),
                text: richtext::prepare_rich_text_for_upload(&o.text, &[], &mut ctx),
            })
            .collect();
        let correct_answers: Vec<Value> = match q.kind {
            Kind::Single | Kind::Multiple => own
                .iter()
                .filter(|v| options.iter().any(|o| &o.id == *v))
                .map(|v| Value::String(v.clone()))
                .collect(),
            Kind::Text => own
                .iter()
                .filter(|v| !v.trim().is_empty())
                .map(|v| Value::String(v.clone()))
                .collect(),
            Kind::Subjective => Vec::new(),
        };
        if correct_answers.is_empty() {
            continue;
        }
        let mut item = json!({
            "question_id": q.id,
            "type": q_type,
            "stem": stem,
            "correct_answers": correct_answers,
        });
        if q_type == "text" {
            item["blanks"] = json!(correct_answers.len());
        } else if !options.is_empty() {
            item["options"] = serde_json::to_value(&options).unwrap_or(Value::Null);
        }
        items.push(item);
    }
    if items.is_empty() {
        return Err("没有可分享的本人作答".into());
    }
    let mut bundle = json!({
        "tid": qa::sanitize_task_id(tid),
        "cid": cid,
        "task_name": task_name,
        "course_name": course_name,
        "questions": items,
    });
    if let Some(images) = ctx.into_images() {
        bundle["images"] = serde_json::to_value(&images).unwrap_or(Value::Null);
    }
    serde_json::to_string(&bundle).map_err(|e| format!("序列化题单失败: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::uooc::quiz::model::OptionItem;

    #[test]
    fn own_answer_bundle_contains_only_user_answers() {
        let questions = vec![
            Question {
                id: "q1".into(),
                text: "单选题？".into(),
                kind: Kind::Single,
                options: vec![
                    OptionItem { id: "A".into(), text: "甲".into() },
                    OptionItem { id: "B".into(), text: "乙".into() },
                ],
                blanks: 0,
                images: vec![],
                question_type_code: None,
            },
            Question {
                id: "q2".into(),
                text: "未作答？".into(),
                kind: Kind::Single,
                options: vec![OptionItem { id: "A".into(), text: "甲".into() }],
                blanks: 0,
                images: vec![],
                question_type_code: None,
            },
        ];
        let answers: super::Answers = std::collections::BTreeMap::from([("q1".into(), vec!["B".into()])]);
        let json = build_own_answer_bundle("42", "99", "期末考试", "艺术的星空", &questions, &answers)
            .unwrap();
        let value: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["tid"], "99");
        assert_eq!(value["questions"].as_array().unwrap().len(), 1);
        assert_eq!(value["questions"][0]["correct_answers"], json!(["B"]));
        assert!(value.get("score").is_none());
        assert!(value.get("correct_answers").is_none());
    }
}
