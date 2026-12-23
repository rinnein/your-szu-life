mod parse;
mod prefs;
mod prompt;
mod solver;
mod tools;

use super::quiz::model::{AiSessionEntry, Answers, QaMatchEvidence, Question, Review};
use super::quiz::richtext::{find_markdown_images, parse_pic_reference, BankImage};
use super::Service;
use std::collections::{BTreeMap, HashSet};
use std::sync::{LazyLock, Mutex};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub use prefs::{Input as PrefsInput, Prefs, View as PrefsView};
pub use prompt::ReferenceExample;

use prompt::SolverOptions;
use szu_ai::ProviderConfig;

/// 进程内记录「当前模型不支持图片输入」，避免每个批次都先失败再降级。
static VISION_UNSUPPORTED_MODELS: LazyLock<Mutex<HashSet<String>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

fn vision_key(provider: &ProviderConfig, model: &str) -> String {
    format!("{}\u{1}{}", provider.id, model)
}

fn vision_is_disabled(provider: &ProviderConfig, model: &str) -> bool {
    VISION_UNSUPPORTED_MODELS
        .lock()
        .ok()
        .is_some_and(|models| models.contains(&vision_key(provider, model)))
}

fn mark_vision_disabled(provider: &ProviderConfig, model: &str) {
    if let Ok(mut models) = VISION_UNSUPPORTED_MODELS.lock() {
        models.insert(vision_key(provider, model));
    }
}

fn fail(message: String) -> (Answers, Vec<Review>, Vec<AiSessionEntry>, Option<String>) {
    (Answers::new(), Vec::new(), Vec::new(), Some(message))
}

/// Shared inputs for resolving a list of image references to AI-consumable data URIs.
pub(crate) struct ImageResolutionContext {
    cancel: CancellationToken,
    client: std::sync::Arc<crate::uooc::client::Client>,
    bank_urls: BTreeMap<String, String>,
    server_url: String,
    api_key: Option<String>,
}

impl ImageResolutionContext {
    pub(crate) async fn new(service: &Service) -> Self {
        let snapshot = service.snapshot();
        let server_url = snapshot.settings.qa_server_url.clone();
        let api_key = service.qa_api_key_for_server(Some(&server_url)).await;
        let bank_questions = match service.get_qa_db().await {
            Ok(db) => db.load_all_bank_questions().await.ok(),
            Err(_) => None,
        };
        let bank_urls = bank_questions
            .map(|questions| {
                questions
                    .into_values()
                    .flat_map(|question| question.images)
                    .filter_map(|BankImage { pic_id, url }| {
                        (!pic_id.is_empty() && !url.is_empty()).then_some((pic_id, url))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            cancel: CancellationToken::new(),
            client: service.client(),
            bank_urls,
            server_url,
            api_key,
        }
    }

    /// Resolve a single image reference. Never returns `Err`; failures degrade to
    /// `String::new()` so slot alignment with the markdown references is preserved.
    pub(crate) async fn resolve(&self, src: &str) -> String {
        let src = src.trim();
        if src.is_empty() {
            return String::new();
        }
        let lower = src.to_ascii_lowercase();
        if lower.starts_with("data:image/") {
            // Already a data URI: normalise through quiz_image so non-image / oversized
            // payloads are rejected and the mime type is derived from real bytes.
            return match self.client.quiz_image(src, &self.cancel).await {
                Ok(uri) => uri,
                Err(error) => {
                    log::warn!("AI 图片引用是无效 data URI，已忽略: {error:?}");
                    String::new()
                }
            };
        }
        if lower.starts_with("http://") || lower.starts_with("https://") {
            // Only UOOC hosts may be fetched here; arbitrary hosts would be an SSRF hole.
            return match self.client.quiz_image(src, &self.cancel).await {
                Ok(uri) => uri,
                Err(error) => {
                    log::warn!("AI 图片 URL 无法解析（仅允许 UOOC 域名）: {src} ({error:?})");
                    String::new()
                }
            };
        }

        let pic_id = parse_pic_reference(src).map(str::to_string).unwrap_or_else(|| src.to_string());
        if let Some(url) = self.bank_urls.get(&pic_id) {
            let url = url.trim();
            let url_lower = url.to_ascii_lowercase();
            if url_lower.starts_with("data:image/") {
                return match self.client.quiz_image(url, &self.cancel).await {
                    Ok(uri) => uri,
                    Err(error) => {
                        log::warn!("题库本地图片缓存不是有效图片: {pic_id} ({error:?})");
                        String::new()
                    }
                };
            }
            if url_lower.starts_with("http://") || url_lower.starts_with("https://") {
                return match self.client.quiz_image(url, &self.cancel).await {
                    Ok(uri) => uri,
                    Err(error) => {
                        log::warn!("题库本地图片缓存 URL 无法解析: {pic_id} ({error:?})");
                        String::new()
                    }
                };
            }
            log::warn!("题库本地图片缓存来源不受支持: {pic_id}");
            return String::new();
        }

        match super::quiz::qa::fetch_qa_image_as_data_uri(
            &self.server_url,
            self.api_key.as_deref(),
            &pic_id,
        )
        .await
        {
            Ok(Some(uri)) => uri,
            Ok(None) => String::new(),
            Err(error) => {
                log::warn!("题库图片解析失败: {pic_id} ({error})");
                String::new()
            }
        }
    }
}

/// Resolve every markdown image reference in `questions` to a real data URI at the
/// AI boundary. The resulting `Question.images` has exactly one slot per markdown
/// reference (stem first, then options in order), matching `question_image_labels`.
pub(crate) async fn resolve_questions_images(service: &Service, questions: &mut [Question]) {
    let ctx = ImageResolutionContext::new(service).await;
    for question in questions.iter_mut() {
        let mut refs: Vec<String> = Vec::new();
        refs.extend(
            find_markdown_images(&question.text)
                .into_iter()
                .map(|image| image.src),
        );
        for option in &question.options {
            refs.extend(
                find_markdown_images(&option.text)
                    .into_iter()
                    .map(|image| image.src),
            );
        }
        // Preserve any slots that are already usable data URIs (e.g. hydrated by the
        // quiz module) so we never re-fetch or discard real bytes. Only fill in slots
        // that are missing or not yet data URIs.
        let mut resolved = Vec::with_capacity(refs.len());
        for (index, src) in refs.iter().enumerate() {
            if question
                .images
                .get(index)
                .is_some_and(|image| image.trim().starts_with("data:image/"))
            {
                resolved.push(question.images[index].clone());
            } else {
                resolved.push(ctx.resolve(src).await);
            }
        }
        question.images = resolved;
    }
}

/// Resolve caller-supplied subjective-question image references using the same
/// rules as batch questions (data URI, UOOC URL, local bank / QA pic_id).
async fn resolve_subjective_images(service: &Service, images: &[String]) -> Vec<String> {
    let ctx = ImageResolutionContext::new(service).await;
    let mut resolved = Vec::with_capacity(images.len());
    for src in images {
        if src.trim().starts_with("data:image/") {
            // Already a data URI: keep it verbatim (no re-fetch, no re-encode).
            resolved.push(src.clone());
        } else {
            resolved.push(ctx.resolve(src).await);
        }
    }
    resolved
}

pub async fn generate(
    service: &Service,
    questions: &[Question],
    wrong_options_map: &BTreeMap<String, Vec<String>>,
    cancel: &CancellationToken,
    progress_callback: Option<&(dyn Fn(&AiSessionEntry) + Send + Sync)>,
    qa_evidence: &[QaMatchEvidence],
) -> (Answers, Vec<Review>, Vec<AiSessionEntry>, Option<String>) {
    let prefs = service.ai_prefs.lock().unwrap().clone().normalized();
    let global = match szu_ai::store::load(service.credentials.as_ref()) {
        Ok(config) => config,
        Err(error) => return fail(error),
    };
    let Some((provider, model_config)) = global.selected_model_config() else {
        return fail("请先在设置 → AI 配置中添加模型提供商并选择默认模型".into());
    };
    let (provider, model) = (provider.clone(), model_config.id.clone());
    let model_tool_calling = model_config.tool_calling;
    let model_vision = model_config.vision;
    let web_search_ok = prefs.web_search && model_tool_calling;
    let include_images = model_vision && !vision_is_disabled(&provider, &model);
    // 只有工具真的会被启用时才要求 API Key；模型不支持工具调用时联网搜索会
    // 自动降级为提示review，此时缺 key 不应中断整批答题。
    if web_search_ok && provider.vendor.needs_api_key() && provider.api_key.is_empty() {
        return fail("默认 AI 提供商缺少 API Key，请到设置 → AI 配置补全".into());
    }
    log::info!(
        "UOOC AI 能力守卫: model={model}, tool_calling={model_tool_calling}, vision={model_vision}, web_search={web_search_ok}, include_images={include_images}"
    );

    let batch_size = prefs.batch_size.clamp(1, 20);
    let mut all_answers = Answers::new();
    let mut all_reviews = Vec::new();
    if prefs.web_search && !web_search_ok {
        all_reviews.extend(questions.iter().map(|question| Review {
            question_id: question.id.clone(),
            message: "当前模型不支持工具调用，联网搜索已关闭".into(),
            ..Default::default()
        }));
    }
    let mut all_sessions = Vec::new();
    let in_memory_rag = if let Ok(qa_db) = service.get_qa_db().await {
        qa_db.build_in_memory_rag_store(None, None).await.ok()
    } else {
        None
    };

    // Resolve all question images to real data URIs before any prompt is built:
    // the AI contract only accepts data: URIs and labels align by slot index.
    // When the model has no vision, images are never sent to the model, so fetching
    // and decoding them here would only waste network I/O (and could trip on a
    // hostile image endpoint). Keep the placeholder slots for review messages and
    // tell the prompt builder to report image_count = 0 explicitly.
    let mut resolved_questions = questions.to_vec();
    if include_images {
        resolve_questions_images(service, &mut resolved_questions).await;
    }

    let chunks: Vec<&[Question]> = resolved_questions.chunks(batch_size).collect();
    for (batch_idx, chunk) in chunks.iter().enumerate() {
        let permit = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                return (all_answers, all_reviews, all_sessions, Some("已取消".into()));
            }
            permit = service.ai_permits.acquire() => match permit {
                Ok(permit) => permit,
                Err(_) => {
                    return (all_answers, all_reviews, all_sessions, Some("AI 服务不可用".into()));
                }
            }
        };

        let mut session_entry = AiSessionEntry {
            batch_index: batch_idx + 1,
            question_ids: chunk.iter().map(|question| question.id.clone()).collect(),
            question_titles: chunk
                .iter()
                .map(|question| question.text.chars().take(40).collect())
                .collect(),
            model: model.clone(),
            prompt: format!(
                "正在准备批次 {}（共 {} 题）的提示词并请求模型...",
                batch_idx + 1,
                chunk.len()
            ),
            response: String::new(),
            answers: BTreeMap::new(),
            status: "pending".into(),
            error: None,
        };
        if let Some(callback) = progress_callback {
            callback(&session_entry);
        }

        let options = SolverOptions {
            include_reasoning: prefs.include_reasoning,
            web_search: web_search_ok,
            reasoning_effort: prefs.reasoning_effort.clone(),
        };
        let batch_qa_evidence: Vec<QaMatchEvidence> = qa_evidence
            .iter()
            .filter(|item| chunk.iter().any(|question| question.id == item.qid))
            .cloned()
            .collect();
        let built = prompt::build_batch_payload(
            chunk,
            wrong_options_map,
            in_memory_rag.as_ref(),
            options.clone(),
            include_images,
            &batch_qa_evidence,
        );
        session_entry.prompt = built.text.clone();
        if built.rag_count > 0 {
            session_entry.response = format!(
                "[RAG 检索] 本地题库已匹配 {} 道题目的已验证考点作为参考上下文\n\n",
                built.rag_count
            );
        }
        if let Some(callback) = progress_callback {
            callback(&session_entry);
        }

        let (progress_tx, mut progress_rx) = mpsc::unbounded_channel::<String>();
        let mut solving = Box::pin(solver::solve(
            solver::Settings {
                provider: provider.clone(),
                model: model.clone(),
                allow_missing_key: !web_search_ok,
            },
            built,
            cancel,
            Some(progress_tx),
        ));
        let mut live_log = String::new();
        let result = loop {
            tokio::select! {
                result = &mut solving => break result,
                Some(text) = progress_rx.recv() => {
                    live_log.push_str(&text);
                    if let Some(callback) = progress_callback {
                        let mut entry = session_entry.clone();
                        entry.response = live_log.clone();
                        callback(&entry);
                    }
                }
            }
        };
        drop(permit);

        match result {
            Ok(outcome) => {
                if outcome.images_omitted {
                    mark_vision_disabled(&provider, &model);
                }
                let parsed = match parse::parse_answers(&outcome.raw, chunk) {
                    Ok(parsed) => parsed,
                    Err(error) => {
                        session_entry.status = "error".into();
                        session_entry.error = Some(error.clone());
                        if let Some(callback) = progress_callback {
                            callback(&session_entry);
                        }
                        all_sessions.push(session_entry);
                        return (all_answers, all_reviews, all_sessions, Some(error));
                    }
                };
                session_entry.status = "completed".into();
                session_entry.answers = parsed.answers.clone();
                session_entry.response = if outcome.tool_log.is_empty() {
                    outcome.raw.clone()
                } else {
                    format!("{}\n{}", outcome.tool_log.trim_end(), outcome.raw)
                };
                let images_omitted = outcome.images_omitted
                    || (!include_images && chunk.iter().any(|q| !q.images.is_empty()));

                for question in *chunk {
                    let selected = parsed
                        .answers
                        .get(&question.id)
                        .cloned()
                        .unwrap_or_default();
                    if images_omitted && !question.images.is_empty() {
                        let only_images = prompt::only_images(question);
                        all_reviews.push(Review {
                            question_id: question.id.clone(),
                            answers: selected.clone(),
                            message: if only_images {
                                format!(
                                    "当前模型不支持图片输入，题目仅含图片，无法可靠作答（共 {} 张图片）",
                                    question.images.len()
                                )
                            } else {
                                format!(
                                    "当前模型不支持图片输入，已按纯文本作答（本题含 {} 张图片）",
                                    question.images.len()
                                )
                            },
                            ..Default::default()
                        });
                    }
                    if prefs.web_search && outcome.tools_disabled {
                        all_reviews.push(Review {
                            question_id: question.id.clone(),
                            answers: selected.clone(),
                            message: "当前模型不支持工具调用，已关闭联网搜索".into(),
                            ..Default::default()
                        });
                    }
                    let reason = parsed
                        .reasons
                        .get(&question.id)
                        .filter(|reason| !reason.trim().is_empty())
                        .map(|reason| format!("\n理由/解析：{}", reason.trim()))
                        .unwrap_or_default();
                    all_reviews.push(Review {
                        question_id: question.id.clone(),
                        answers: selected.clone(),
                        probabilities: Default::default(),
                        message: format!("AI 模型 ({model}) 判定推荐答案{reason}"),
                    });
                    all_answers.insert(question.id.clone(), selected);
                }

                if let Some(callback) = progress_callback {
                    callback(&session_entry);
                }
                all_sessions.push(session_entry);
            }
            Err(error) => {
                session_entry.status = "error".into();
                session_entry.error = Some(error.clone());
                if let Some(callback) = progress_callback {
                    callback(&session_entry);
                }
                all_sessions.push(session_entry);
                return (all_answers, all_reviews, all_sessions, Some(error));
            }
        }
    }

    (all_answers, all_reviews, all_sessions, None)
}

pub async fn generate_subjective_answer(
    service: &Service,
    stem: &str,
    context: Option<&str>,
    reference_examples: &[ReferenceExample],
    images: &[String],
    cancel: &CancellationToken,
) -> Result<String, String> {
    let prefs = service.ai_prefs.lock().unwrap().clone().normalized();
    let global = szu_ai::store::load(service.credentials.as_ref())?;
    let Some((provider, model_config)) = global.selected_model_config() else {
        return Err("请先在设置 → AI 配置中添加模型提供商并选择默认模型".into());
    };
    let (provider, model) = (provider.clone(), model_config.id.clone());
    let include_images = model_config.vision && !vision_is_disabled(&provider, &model);
    log::info!(
        "UOOC 主观题 AI 能力守卫: model={model}, tool_calling={}, vision={}, include_images={include_images}",
        model_config.tool_calling,
        model_config.vision
    );
    let options = SolverOptions {
        include_reasoning: prefs.include_reasoning,
        web_search: false,
        reasoning_effort: prefs.reasoning_effort.clone(),
    };

    // Merge markdown image references in the stem with the caller-provided image
    // slots, then resolve all of them to real data URIs before building the payload.
    // When the caller already hydrated the same `#<pic_id>` from the stem, both
    // routes resolve to the same data URI; dedupe by resolved value so the model
    // never sees the same image twice.
    let stem_refs: Vec<String> = find_markdown_images(stem)
        .into_iter()
        .map(|image| image.src)
        .collect();
    let mut refs = stem_refs;
    refs.extend(images.iter().cloned());
    let mut resolved_images = Vec::with_capacity(refs.len());
    let mut seen_images = HashSet::new();
    for image in resolve_subjective_images(service, &refs).await {
        if !image.trim().is_empty() && seen_images.insert(image.clone()) {
            resolved_images.push(image);
        }
    }
    let built = prompt::build_subjective_payload(
        stem,
        context,
        reference_examples,
        &resolved_images,
        options.clone(),
        include_images,
    );
    let outcome = solver::solve(
        solver::Settings {
            provider: provider.clone(),
            model: model.clone(),
            // 主观题从不注册工具，缺 Key 时交给用户配置提示而非硬中断。
            allow_missing_key: true,
        },
        built,
        cancel,
        None,
    )
    .await?;
    if outcome.images_omitted {
        mark_vision_disabled(&provider, &model);
    }
    if outcome.raw.trim().is_empty() {
        return Err("AI 返回了空答案".into());
    }
    Ok(outcome.raw.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::uooc::quiz::model::{Kind, OptionItem};
    use crate::uooc::tests::{root, service_test, Server};
    use std::sync::{Arc, Mutex};

    #[tokio::test]
    async fn resolve_questions_images_aligns_slots_with_markdown_references() {
        let root = root();
        let service = service_test(root.clone());

        const PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFAAH/q842iQAAAABJRU5ErkJggg==";
        let png_uri = format!("data:image/png;base64,{PNG_B64}");

        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let recorded = seen.clone();
        let server = Server::bytes(move |request| {
            recorded.lock().unwrap().push(request.path.clone());
            if request.path.ends_with("/not-uploaded.jpg") {
                return (404, Vec::new(), String::new());
            }
            (
                200,
                base64::Engine::decode(&base64::engine::general_purpose::STANDARD, PNG_B64)
                    .unwrap(),
                "Content-Type: image/png\r\n".into(),
            )
        });
        service.change(|s| {
            s.session = crate::uooc::model::SessionStatus::Ready;
            s.settings.qa_server_url = server.base.clone();
        });
        // Pre-seed an API key so resolution never attempts /api/auth/anonymous-key.
        service.save_qa_api_key("test-key".into()).unwrap();

        // Local bank row provides a data URI for the `#<local-pic>` reference.
        {
            use crate::uooc::quiz::qa::{LocalBankQuestion, QaUploadOption};
            use crate::uooc::quiz::richtext::BankImage;
            let db = service.get_qa_db().await.unwrap();
            db.upsert_bank_question(
                &LocalBankQuestion {
                    cid: "c".into(),
                    course_name: None,
                    tid: "t".into(),
                    task_name: None,
                    question_id: "q1".into(),
                    question_type: "single".into(),
                    stem: None,
                    options: Some(Vec::<QaUploadOption>::new()),
                    blanks: 0,
                    answers: Vec::new(),
                    correct_answers: Vec::new(),
                    images: vec![BankImage {
                        pic_id: "local-pic".into(),
                        url: png_uri.clone(),
                    }],
                    uploaded: true,
                    updated_at_ms: 1,
                },
                Some("c"),
                Some("t"),
            )
            .await
            .unwrap();
        }

        let mut questions = vec![Question {
            id: "q1".into(),
            text: "如图 ![甲](#<local-pic>) ![乙](#<qa-pic>)".into(),
            kind: Kind::Single,
            options: vec![
                OptionItem {
                    // Non-UOOC absolute URL: rejected without any network request.
                    id: "A".into(),
                    text: "![丙](https://example.invalid/a.png)".into(),
                },
                OptionItem {
                    id: "B".into(),
                    text: "![丁](not-uploaded.jpg)".into(),
                },
            ],
            blanks: 0,
            images: Vec::new(),
            question_type_code: None,
        }];

        resolve_questions_images(&service, &mut questions).await;

        assert_eq!(questions[0].images.len(), 4);
        // Slot 0 comes from the local bank data URI (fast path, no network).
        assert_eq!(questions[0].images[0], png_uri);
        // Slot 1 is fetched from the QA server by pic_id.
        assert_eq!(questions[0].images[1], png_uri);
        // Slot 2 is a non-UOOC absolute URL: rejected for SSRF safety, empty placeholder.
        assert_eq!(questions[0].images[2], "");
        // Slot 3 is a bare filename with no QA hit → empty placeholder.
        assert_eq!(questions[0].images[3], "");
        assert!(!questions[0].images[2].contains("not-uploaded.jpg"));

        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(seen.contains(&"/api/images/qa-pic".to_string()));
        assert!(seen.contains(&"/api/images/not-uploaded.jpg".to_string()));

        assert_eq!(
            super::prompt::question_image_labels(&questions[0]).len(),
            questions[0].images.len()
        );

        std::fs::remove_dir_all(root).unwrap();
    }
}
