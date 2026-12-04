use crate::uooc::quiz::db::QaDatabase;
use crate::uooc::quiz::model::{Answers, QaMatchInfo, Question, Review};
use crate::uooc::quiz::qa::{
    build_embedding_text, compute_local_embedding, http_client, is_option_match,
    query_task_answers, resolve_api_base, search_questions_local_only, QaUploadOption,
    EMBEDDING_DIMENSIONS,
};
use crate::uooc::quiz::richtext::BankImage;

/// 拉取指定课程的题组并落库到本地题库，再对给定题目做纯本地预匹配。
///
/// 仅访问 `GET /api/courses/{cid}` 的 `taskGroups`，不会枚举
/// `/api/automation/tasks`，因此不会拉取其他课程的题目。
/// `on_progress` 依次报告 tasks（题组列表）、questions（落库）与 matching 阶段。
pub async fn prepare_course_bank(
    qa_db: &QaDatabase,
    server_url: &str,
    api_key: Option<&str>,
    cid: &str,
    questions: &[Question],
    on_progress: Option<&(dyn Fn(crate::uooc::model::QaPrepareProgress) + Send + Sync)>,
) -> Result<crate::uooc::model::QaPrepareResult, String> {
    let emit = |stage: &str, current: usize, total: usize, message: String| {
        if let Some(cb) = on_progress {
            cb(crate::uooc::model::QaPrepareProgress {
                stage: stage.to_string(),
                current,
                total,
                message,
            });
        }
    };
    let base = resolve_api_base(server_url);
    let client = http_client()?;

    // 1. 列题组（课程不存在时 taskGroups 为空，按空处理）
    let url = format!("{base}/courses/{cid}");
    let mut req = client.get(&url);
    if let Some(key) = api_key {
        req = req.header("x-api-key", key);
    }
    let mut tids = Vec::new();
    match req.send().await {
        Ok(resp) => match resp.json::<serde_json::Value>().await {
            Ok(data) => {
                if let Some(groups) = data["taskGroups"].as_array() {
                    for g in groups {
                        if let Some(tid) = g["tid"].as_str() {
                            tids.push(tid.to_string());
                        }
                    }
                }
            }
            Err(error) => {
                log::warn!("解析课程 {cid} 题组响应失败: {error}");
            }
        },
        Err(error) => {
            log::warn!("请求课程 {cid} 题组失败: {error}");
        }
    }
    if !tids.is_empty() {
        emit(
            "tasks",
            0,
            tids.len(),
            format!("课程题组 {} 个", tids.len()),
        );
    }
    for (i, _) in tids.iter().enumerate() {
        emit(
            "tasks",
            i + 1,
            tids.len(),
            format!("读取题组 {}/{}", i + 1, tids.len()),
        );
    }

    // 2. 逐题组拉题落库（单题组失败跳过）
    let mut loaded = 0usize;
    for (idx, tid) in tids.iter().enumerate() {
        emit(
            "questions",
            idx + 1,
            tids.len(),
            format!("保存题组 {}/{}", idx + 1, tids.len()),
        );
        let qs = match query_task_answers(server_url, api_key, tid, Some(cid)).await {
            Ok(qs) => qs,
            Err(error) => {
                log::warn!("拉取课程 {cid} 题组 {tid} 的答案失败，跳过该题组: {error}");
                Vec::new()
            }
        };
        for q in qs {
            let Some(qid) = q.question_id else { continue };
            let stem = q.stem.clone().unwrap_or_default();
            let opts: Option<Vec<QaUploadOption>> = q.options.as_ref().map(|opts| {
                opts.iter()
                    .map(|o| QaUploadOption {
                        id: o.id.clone(),
                        text: o.text.clone(),
                    })
                    .collect()
            });
            let embedding = match q.stem_embedding {
                Some(ref v) if v.len() == EMBEDDING_DIMENSIONS => v.clone(),
                _ => compute_local_embedding(&build_embedding_text(Some(&stem), opts.as_deref())),
            };
            let all_answers: Vec<crate::uooc::quiz::qa::LocalBankAnswer> = q
                .answers
                .iter()
                .map(|a| crate::uooc::quiz::qa::LocalBankAnswer {
                    id: a.id,
                    values: a
                        .values
                        .iter()
                        .cloned()
                        .map(serde_json::Value::String)
                        .collect(),
                    is_correct: a.is_correct,
                    source: "share".into(),
                    confidence: a.confidence.unwrap_or(1.0),
                })
                .collect();
            let images: Vec<BankImage> = q
                .images
                .iter()
                .map(|image| BankImage {
                    pic_id: image.pic_id.clone(),
                    url: image.url.clone(),
                })
                .collect();
            match qa_db
                .upsert_server_question_with_all_answers(
                    Some(cid),
                    tid,
                    &qid,
                    q.question_type.as_deref().unwrap_or("single"),
                    &stem,
                    opts.as_deref(),
                    &images,
                    &all_answers,
                    &embedding,
                )
                .await
            {
                Ok(()) => loaded += 1,
                Err(error) => {
                    log::warn!("保存课程 {cid} 题组 {tid} 的题目 {qid} 失败，跳过该题: {error}");
                }
            }
        }
        emit(
            "questions",
            idx + 1,
            tids.len(),
            format!("保存题组 {}/{}", idx + 1, tids.len()),
        );
    }

    // 3. 纯本地匹配
    let (answers, reviews, wrong_options, matches) = match_against_local_bank(
        qa_db,
        questions,
        Some(&|cur, total| emit("matching", cur, total, format!("本地匹配 {cur}/{total}"))),
    )
    .await;
    let stats = crate::uooc::model::QaPrepareStats {
        task_groups: tids.len(),
        questions_loaded: loaded,
        matched: answers.len(),
    };
    Ok(crate::uooc::model::QaPrepareResult {
        answers,
        reviews,
        wrong_options,
        stats,
        matches,
    })
}

/// 仅用本地题库匹配：精确 ID 命中 + 本地向量相似。
/// 返回 (答案, 理由, 错误选项, 题号→结构化匹配信息)。
pub async fn match_against_local_bank(
    qa_db: &QaDatabase,
    questions: &[Question],
    on_progress: Option<&(dyn Fn(usize, usize) + Send + Sync)>,
) -> (
    Answers,
    Vec<Review>,
    Answers,
    std::collections::BTreeMap<String, QaMatchInfo>,
) {
    let local_bank = qa_db.load_all_bank_questions().await.unwrap_or_default();
    let mut answers = Answers::new();
    let mut reviews = Vec::new();
    let mut wrong_options = Answers::new();
    let mut matches = std::collections::BTreeMap::new();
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
                matches.insert(
                    q.id.clone(),
                    QaMatchInfo {
                        locked: true,
                        confidence: 1.0,
                        exact: true,
                        ..Default::default()
                    },
                );
            }
            for ans in &bank_q.answers {
                if !ans.is_correct {
                    wrong_options.entry(q.id.clone()).or_default().extend(
                        ans.values
                            .iter()
                            .filter_map(|v| v.as_str().map(String::from)),
                    );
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
                            message: format!(
                                "题库单题向量命中 (相似度 {:.0}%)",
                                top.similarity * 100.0
                            ),
                        });
                        matches.insert(
                            q.id.clone(),
                            QaMatchInfo {
                                locked: true,
                                confidence: top.similarity,
                                exact: false,
                                ..Default::default()
                            },
                        );
                    }
                } else if top.similarity > 0.70 {
                    reviews.push(Review {
                        question_id: q.id.clone(),
                        answers: vec![],
                        probabilities: Default::default(),
                        message: format!(
                            "测验相似考点参考 (相似度 {:.0}%)",
                            top.similarity * 100.0
                        ),
                    });
                    matches.insert(
                        q.id.clone(),
                        QaMatchInfo {
                            locked: false,
                            confidence: top.similarity,
                            exact: false,
                            supporting_answers: top.answers.clone(),
                            reference_stem: top.stem.clone(),
                        },
                    );
                }
            }
        }
        if let Some(cb) = on_progress {
            cb(idx + 1, questions.len());
        }
    }
    (answers, reviews, wrong_options, matches)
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
            question_type_code: None,
        }
    }

    /// Build a unit vector whose cosine similarity with `query` (a unit vector)
    /// is approximately `target`. Used to exercise the vector/fuzzy branches
    /// without relying on unpredictable natural-language embedding scores.
    fn controlled_embedding(query: &[f32], target: f64) -> Vec<f32> {
        let mut v: Vec<f32> = query.iter().map(|x| x * target as f32).collect();
        // Pick an orthogonal direction via Gram-Schmidt on the smallest component axis.
        let mut idx = 0;
        for i in 1..query.len() {
            if query[i].abs() < query[idx].abs() {
                idx = i;
            }
        }
        let mut ortho = vec![0.0f32; query.len()];
        ortho[idx] = 1.0;
        let dot: f32 = query.iter().zip(ortho.iter()).map(|(a, b)| a * b).sum();
        for i in 0..query.len() {
            ortho[i] -= dot * query[i];
        }
        let norm: f32 = ortho.iter().map(|x| x * x).sum::<f32>().sqrt();
        let scale = (1.0 - target * target).sqrt() as f32 / norm;
        for i in 0..query.len() {
            v[i] += ortho[i] * scale;
        }
        v
    }

    fn query_embedding(q: &crate::uooc::quiz::model::Question) -> Vec<f32> {
        let opts: Vec<QaUploadOption> = q
            .options
            .iter()
            .map(|o| QaUploadOption {
                id: o.id.clone(),
                text: o.text.clone(),
            })
            .collect();
        compute_local_embedding(&build_embedding_text(Some(&q.text), Some(&opts)))
    }

    #[tokio::test]
    async fn matches_exact_bank_id_and_reports_progress() {
        let dir = tempfile::tempdir().unwrap();
        let qa_db = QaDatabase::open(&dir.path().join("qa.db")).await.unwrap();
        let embedding = vec![0.0f32; 512];
        qa_db
            .upsert_server_question(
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
        let (answers, reviews, _wrong, matches) = match_against_local_bank(
            &qa_db,
            &[question("q1", "题目一")],
            Some(&|cur, total| seen.lock().unwrap().push((cur, total))),
        )
        .await;
        assert_eq!(
            answers.get("q1").map(|v| v.as_slice()),
            Some(&["a".to_string()][..])
        );
        assert!(reviews.iter().any(|r| r.message.contains("题库")));
        assert_eq!(*progress.lock().unwrap(), vec![(1, 1)]);
        let info = matches
            .get("q1")
            .expect("exact ID hit must record match info");
        assert!(info.locked);
        assert!(info.exact);
        assert_eq!(info.confidence, 1.0);
        assert!(info.supporting_answers.is_empty());
        assert!(info.reference_stem.is_empty());
    }

    #[tokio::test]
    async fn vector_high_similarity_is_locked_with_confidence() {
        let dir = tempfile::tempdir().unwrap();
        let qa_db = QaDatabase::open(&dir.path().join("qa.db")).await.unwrap();
        let q = question("vector-q", "向量命中测试题干");
        let query = query_embedding(&q);
        // 0.95 > 0.85 confirm threshold; high-similarity branch must lock.
        let embedding = controlled_embedding(&query, 0.95);
        qa_db
            .upsert_server_question(
                Some("42"),
                "100",
                "bank-vector",
                "single",
                "向量命中测试题干",
                None,
                &[],
                &["A".into()],
                &embedding,
            )
            .await
            .unwrap();

        let (answers, _reviews, _wrong, matches) =
            match_against_local_bank(&qa_db, &[q], None).await;
        assert_eq!(
            answers.get("vector-q").map(|v| v.as_slice()),
            Some(&["a".to_string()][..])
        );
        let info = matches
            .get("vector-q")
            .expect("vector hit must record match info");
        assert!(info.locked);
        assert!(!info.exact);
        assert!(
            (info.confidence - 0.95).abs() < 0.01,
            "confidence={}",
            info.confidence
        );
    }

    #[tokio::test]
    async fn fuzzy_similarity_exposes_supporting_evidence_without_locking() {
        let dir = tempfile::tempdir().unwrap();
        let qa_db = QaDatabase::open(&dir.path().join("qa.db")).await.unwrap();
        let q = question("fuzzy-q", "模糊参考测试题干");
        let query = query_embedding(&q);
        // 0.80 lies in the 0.70..=0.85 fuzzy band: no answer, but evidence recorded.
        let embedding = controlled_embedding(&query, 0.80);
        qa_db
            .upsert_server_question(
                Some("42"),
                "100",
                "bank-fuzzy",
                "single",
                "模糊参考测试题干",
                None,
                &[],
                &["A".into()],
                &embedding,
            )
            .await
            .unwrap();

        let (answers, _reviews, _wrong, matches) =
            match_against_local_bank(&qa_db, &[q], None).await;
        assert!(
            answers.get("fuzzy-q").is_none(),
            "fuzzy hit must not fill an answer"
        );
        let info = matches
            .get("fuzzy-q")
            .expect("fuzzy hit must record match info");
        assert!(!info.locked);
        assert!(!info.exact);
        assert!(
            (info.confidence - 0.80).abs() < 0.01,
            "confidence={}",
            info.confidence
        );
        assert_eq!(info.supporting_answers, vec!["A".to_string()]);
        assert_eq!(info.reference_stem, "模糊参考测试题干");
    }
}
