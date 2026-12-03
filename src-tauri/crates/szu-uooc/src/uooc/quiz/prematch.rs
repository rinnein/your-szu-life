use crate::uooc::quiz::db::QaDatabase;
use crate::uooc::quiz::model::{Answers, Question, Review};
use crate::uooc::quiz::qa::{build_embedding_text, is_option_match, search_questions_local_only, QaUploadOption};

/// 仅用本地题库匹配：精确 ID 命中 + 本地向量相似；返回 (答案, 理由, 错误选项)
pub async fn match_against_local_bank(
    qa_db: &QaDatabase,
    questions: &[Question],
    on_progress: Option<&dyn Fn(usize, usize)>,
) -> (Answers, Vec<Review>, Answers) {
    let local_bank = qa_db.load_all_bank_questions().await.unwrap_or_default();
    let mut answers = Answers::new();
    let mut reviews = Vec::new();
    let mut wrong_options = Answers::new();
    for (idx, q) in questions.iter().enumerate() {
        if let Some(bank_q) = local_bank
            .get(&q.id)
            .or_else(|| local_bank.values().find(|item| item.question_id == q.id))
        {
            let correct: Vec<String> = if !bank_q.correct_answers.is_empty() {
                bank_q.correct_answers.clone()
            } else {
                bank_q
                    .answers
                    .iter()
                    .filter(|a| a.is_correct)
                    .flat_map(|a| a.values.iter().filter_map(|v| v.as_str().map(String::from)))
                    .collect()
            };
            if !correct.is_empty() {
                let mapped: Vec<String> = correct
                    .iter()
                    .map(|ans| {
                        q.options
                            .iter()
                            .find(|o| is_option_match(o, ans))
                            .map(|o| o.id.clone())
                            .unwrap_or_else(|| ans.clone())
                    })
                    .collect();
                answers.insert(q.id.clone(), mapped.clone());
                reviews.push(Review {
                    question_id: q.id.clone(),
                    answers: mapped,
                    probabilities: Default::default(),
                    message: "题库单题ID精确命中 (来自本地题库)".into(),
                });
            }
            for ans in &bank_q.answers {
                if !ans.is_correct {
                    wrong_options
                        .entry(q.id.clone())
                        .or_default()
                        .extend(ans.values.iter().filter_map(|v| v.as_str().map(String::from)));
                }
            }
            if let Some(cb) = on_progress {
                cb(idx + 1, questions.len());
            }
            continue;
        }
        let opts: Vec<QaUploadOption> = q
            .options
            .iter()
            .map(|o| QaUploadOption {
                id: o.id.clone(),
                text: o.text.clone(),
            })
            .collect();
        let query = build_embedding_text(Some(&q.text), Some(&opts));
        if let Ok(matched) = search_questions_local_only(qa_db, &query, 3).await {
            if let Some(top) = matched.first() {
                if top.similarity > 0.85 || top.question_id == q.id {
                    let mapped: Vec<String> = top
                        .answers
                        .iter()
                        .map(|ans| {
                            q.options
                                .iter()
                                .find(|o| is_option_match(o, ans))
                                .map(|o| o.id.clone())
                                .unwrap_or_else(|| ans.clone())
                        })
                        .collect();
                    if !mapped.is_empty() {
                        answers.insert(q.id.clone(), mapped.clone());
                        reviews.push(Review {
                            question_id: q.id.clone(),
                            answers: mapped,
                            probabilities: Default::default(),
                            message: format!("题库单题向量命中 (相似度 {:.0}%)", top.similarity * 100.0),
                        });
                    }
                } else if top.similarity > 0.70 {
                    reviews.push(Review {
                        question_id: q.id.clone(),
                        answers: vec![],
                        probabilities: Default::default(),
                        message: format!("测验相似考点参考 (相似度 {:.0}%)", top.similarity * 100.0),
                    });
                }
            }
        }
        if let Some(cb) = on_progress {
            cb(idx + 1, questions.len());
        }
    }
    (answers, reviews, wrong_options)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::uooc::quiz::db::QaDatabase;
    use crate::uooc::quiz::qa::QaUploadOption;

    fn question(id: &str, text: &str) -> crate::uooc::quiz::model::Question {
        crate::uooc::quiz::model::Question {
            id: id.to_string(),
            text: text.to_string(),
            kind: crate::uooc::quiz::model::Kind::Single,
            options: vec![
                crate::uooc::quiz::model::OptionItem {
                    id: "a".into(),
                    text: "选项A".into(),
                },
                crate::uooc::quiz::model::OptionItem {
                    id: "b".into(),
                    text: "选项B".into(),
                },
            ],
            blanks: 0,
            images: vec![],
        }
    }

    #[tokio::test]
    async fn matches_exact_bank_id_and_reports_progress() {
        let dir = tempfile::tempdir().unwrap();
        let qa_db = QaDatabase::open(&dir.path().join("qa.db")).await.unwrap();
        let embedding = vec![0.0f32; 512];
        qa_db.upsert_server_question(
            Some("42"),
            "100",
            "q1",
            "single",
            "题目一",
            Some(&[QaUploadOption {
                id: "a".into(),
                text: "选项A".into(),
            }]),
            &[],
            &["A".into()],
            &embedding,
        )
        .await
        .unwrap();

        let progress = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = progress.clone();
        let (answers, reviews, _wrong) = match_against_local_bank(
            &qa_db,
            &[question("q1", "题目一")],
            Some(&|cur, total| seen.lock().unwrap().push((cur, total))),
        )
        .await;
        assert_eq!(answers.get("q1").map(|v| v.as_slice()), Some(&["a".to_string()][..]));
        assert!(reviews.iter().any(|r| r.message.contains("题库")));
        assert_eq!(*progress.lock().unwrap(), vec![(1, 1)]);
    }
}
